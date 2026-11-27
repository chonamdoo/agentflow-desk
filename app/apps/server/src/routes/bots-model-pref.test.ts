import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../bots/core/bot-store";
import { createBotPlatformWiring } from "../bots/p45-wiring/adapters";
import { executeBotChatTurn } from "../bots/runtime/bot-chat-runtime";
import {
  type BotModelExecutor,
  type BotModelExecutionRequest,
  createCompositeBotModelExecutor,
  createRunnerBotModelExecutor,
  executeBotRunLive,
} from "../bots/runtime/bot-live-run";
import { createHttpTextBotModelExecutor } from "../bots/runtime/http-text-executor";
import { openDatabase } from "../db/client";
import type { RunnerPort } from "../services/runner-port";
import { MemorySecretStore } from "../services/secrets";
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

  it("forwards bot_pref and choice_list guidance in executeBotChatTurn and bumps epoch + voids approvals on pref change", async () => {
    const homeDir = makeTempDir("afdesk-bot-chat-pref-");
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
        botId: "bot-pref-chat",
        slug: "bot-pref-chat",
        displayName: "Chat Pref Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-pref-chat"),
        autonomyLevel: 1,
        execTier: 1,
      });

      db.prepare(
        `INSERT INTO bot_approvals (
           approval_id, bot_id, run_id, action_id, action_class,
           reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at
         ) VALUES (?, ?, ?, ?, ?, 0, 1, ?, ?, 'approved', ?, ?)`,
      ).run(
        "appr-1",
        created.bot.botId,
        "run-pref-1",
        "act-1",
        "write_external",
        sha256Hex("p"),
        created.bot.policyEpoch,
        1000,
        9999999999999,
      );

      const initialEpoch = created.bot.policyEpoch;
      const patchRes = await routes.request(
        `/${created.bot.botId}`,
        {
          method: "PATCH",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ agentHarness: "codex", model: "gpt-6.2-sol" }),
        },
        LOOPBACK_ENV,
      );
      expect(patchRes.status).toBe(200);
      const patched = (await patchRes.json()) as { bot: { policyEpoch: number } };
      expect(patched.bot.policyEpoch).toBeGreaterThan(initialEpoch);

      const approvalRow = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get("appr-1") as { status: string };
      expect(approvalRow.status).toBe("void");

      const capturedChatReqs: BotModelExecutionRequest[] = [];
      const chatRes = await executeBotChatTurn({
        db,
        botId: created.bot.botId,
        prompt: "Which target should we pick?",
        actorId: "owner-1",
        modelExecutor: {
          execute: async (req) => {
            capturedChatReqs.push(req);
            return "Ready.";
          },
        },
      });
      expect(chatRes.ok).toBe(true);
      expect(capturedChatReqs).toHaveLength(1);
      expect(capturedChatReqs[0]?.preferredHarness).toBe("codex");
      expect(capturedChatReqs[0]?.preferredModel).toBe("gpt-6.2-sol");
      expect(capturedChatReqs[0]?.instructionsMd).toContain("choice_list");
      expect(capturedChatReqs[0]?.instructionsMd).not.toContain("(choice_list or form)");
    } finally {
      opened.close();
    }
  });

  it("routes composite HTTP/runner prefs safely and rejects unavailable preferred harness instead of leaking prefModel", async () => {
    let receivedModel: string | undefined;
    const server = createServer((req, res) => {
      const chunks: Buffer[] = [];
      req.on("data", (c: Buffer) => chunks.push(c));
      req.on("end", () => {
        const parsed = JSON.parse(Buffer.concat(chunks).toString("utf8")) as { model?: string };
        receivedModel = parsed.model;
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(
          JSON.stringify({
            id: "cmpl-1",
            model: parsed.model ?? "qwen2.5:14b",
            choices: [{ index: 0, message: { role: "assistant", content: "ok" } }],
          }),
        );
      });
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const addr = server.address();
    if (!addr || typeof addr === "string") throw new Error("Missing ephemeral port");
    const baseUrl = `http://127.0.0.1:${addr.port}/v1`;

    try {
      const httpExec = createHttpTextBotModelExecutor({
        secrets: new MemorySecretStore(),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });
      const fakeRunner: RunnerPort = {
        isConnected: () => true,
        runnerId: () => "rn-1",
        providers: () => [
          {
            id: "claude",
            displayName: "Claude",
            available: true,
            capabilities: {
              resume: false,
              steer: false,
              interrupt: true,
              approvals: true,
              userQuestions: true,
              subagents: false,
              rollback: false,
              fork: false,
              images: false,
              planMode: false,
              reasoningEffort: true,
              mcp: true,
              skills: true,
            },
            models: [],
          },
        ],
        mcpProxyUrl: () => null,
        waitForConnection: async () => true,
        request: async () =>
          ({
            text: "runner-ok",
          }) as never,
      };
      const runnerExec = createRunnerBotModelExecutor(fakeRunner);
      expect(runnerExec).toBeDefined();
      const composite = createCompositeBotModelExecutor({
        httpTextExecutor: httpExec,
        runnerExecutor: runnerExec,
      });
      expect(composite).toBeDefined();
      const dummyBot = new BotStore(openDatabase(":memory:").client).createBot({
        botId: "bot-comp-1",
        slug: "bot-comp-1",
        displayName: "Composite Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("s"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;
      const httpBinding = {
        harness: "openai-compat",
        model: "qwen2.5:14b",
        authMode: "none" as const,
        endpoint: baseUrl,
        vaultRef: null,
      };

      const autoOut = await composite!.execute({
        bot: dummyBot,
        binding: httpBinding,
        prompt: "hi",
        preferredHarness: "auto",
        preferredModel: "qwen3:32b",
      });
      expect(autoOut).toBe("ok");
      expect(receivedModel).toBe("qwen3:32b");

      const runnerOut = await composite!.execute({
        bot: dummyBot,
        binding: httpBinding,
        prompt: "hi",
        preferredHarness: "claude",
        preferredModel: "opus",
      });
      expect(runnerOut).toBe("runner-ok");

      await expect(
        composite!.execute({
          bot: dummyBot,
          binding: httpBinding,
          prompt: "hi",
          preferredHarness: "codex",
          preferredModel: "gpt-6.2-sol",
        }),
      ).rejects.toMatchObject({ code: "provider_unavailable" });
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });
});
