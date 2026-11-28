import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  BotRealtimeEvent,
  ProviderCapabilities,
  ProviderInfo,
  RunnerCommandName,
  RunnerCommandOf,
  RunnerCommandResult,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import type { BotBrowserManager } from "../../../bots/browser/manager";
import { createBotBrowserToolRegistry } from "../../../bots/browser/tools";
import { listBotChatMessages } from "../../../bots/core/bot-chat-store";
import { BotStore } from "../../../bots/core/bot-store";
import { openDatabase } from "../../../db/client";
import { EventStore } from "../../../events/store";
import { createBotRealtimeBroadcaster } from "../../../realtime/bot-events";
import type { AppServices } from "../../../services/container";
import type { RunnerPort } from "../../../services/runner-port";
import { createMcpHandler } from "../../endpoint";
import { ToolRegistry } from "../../registry";
import { McpTokenStore } from "../../tokens";
import { allTools } from "../index";
import { dispatchBot, listBots } from "./bots";

const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeMcpCaps(mcp: boolean): ProviderCapabilities {
  return {
    resume: true,
    steer: false,
    interrupt: true,
    approvals: true,
    userQuestions: false,
    subagents: false,
    rollback: false,
    fork: false,
    images: false,
    planMode: false,
    reasoningEffort: false,
    mcp,
    skills: false,
    oneShot: true,
  };
}

function createRunnerFixture(
  providerId: string,
  mcp: boolean,
  onOneShot: (cmd: RunnerCommandOf<"provider.oneShot">) => Promise<string>,
): {
  readonly runner: RunnerPort;
  readonly calls: Array<RunnerCommandOf<"provider.oneShot">>;
} {
  const calls: Array<RunnerCommandOf<"provider.oneShot">> = [];
  const runner: RunnerPort = {
    isConnected: () => true,
    runnerId: () => "runner-handoff-test",
    providers: () => [
      {
        id: providerId,
        displayName: providerId,
        capabilities: makeMcpCaps(mcp),
        models: [
          {
            id: `${providerId}-default`,
            label: `${providerId}-default`,
            efforts: [],
            isDefault: true,
          },
        ],
      } satisfies ProviderInfo,
    ],
    mcpProxyUrl: () => null,
    waitForConnection: async () => true,
    request: async <N extends RunnerCommandName>(
      command: RunnerCommandOf<N>,
    ): Promise<RunnerCommandResult<N>> => {
      if (command.name === "provider.oneShot") {
        const cmd = command as RunnerCommandOf<"provider.oneShot">;
        calls.push(cmd);
        const text = await onOneShot(cmd);
        return { text, model: cmd.model ?? `${providerId}-default` } as RunnerCommandResult<N>;
      }
      throw new Error(`Unexpected command: ${command.name}`);
    },
  };
  return { runner, calls };
}

function createHandoffEnv(
  onOneShot?: (cmd: RunnerCommandOf<"provider.oneShot">) => Promise<string>,
) {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botStore = new BotStore(db);
  const homeDir = mkdtempSync(join(tmpdir(), "codeden-bots-handoff-"));
  tempDirs.push(homeDir);
  const broadcastEvents: BotRealtimeEvent[] = [];
  const eventStore = new EventStore(opened.db);
  const broadcaster = createBotRealtimeBroadcaster({
    hub: {
      broadcastBotEvent: (ev) => {
        broadcastEvents.push(ev);
      },
    },
    store: eventStore,
  });
  const runnerFixture = createRunnerFixture(
    "opencode",
    true,
    onOneShot ?? (async (cmd) => `answer:${cmd.prompt.slice(0, 60)}`),
  );
  const tokens = new McpTokenStore(opened.db);
  const services = {
    botDb: db,
    botBroadcaster: broadcaster,
    runner: runnerFixture.runner,
    mcpTokens: tokens,
    paths: { home: homeDir },
    settings: { get: () => ({ appearance: { language: "ko" } }) },
    flags: {},
    roleFlags: {},
    projects: { list: () => [] },
    images: { availableNow: () => false },
    sessionRepo: { find: () => undefined, get: () => undefined },
    factory: {
      isUnattended: () => false,
      isBuilder: () => false,
      isScout: () => false,
      isLens: () => false,
    },
  } as unknown as AppServices;

  const alpha = botStore.createBot({
    botId: "bot-alpha",
    slug: "coding-bot",
    displayName: "코딩 봇",
    kind: "specialist",
    role: "coding_coordinator",
    soulSha256: sha256Hex("alpha"),
    autonomyLevel: 2,
    execTier: 1,
  }).bot;

  const beta = botStore.createBot({
    botId: "bot-beta",
    slug: "email-bot",
    displayName: "이메일 봇",
    kind: "specialist",
    role: "inbox",
    soulSha256: sha256Hex("beta"),
    autonomyLevel: 2,
    execTier: 1,
  }).bot;

  const gamma = botStore.createBot({
    botId: "bot-gamma",
    slug: "research-bot",
    displayName: "리서치 봇",
    kind: "specialist",
    role: "research_watch",
    soulSha256: sha256Hex("gamma"),
    autonomyLevel: 2,
    execTier: 1,
  }).bot;

  const delta = botStore.createBot({
    botId: "bot-delta",
    slug: "ops-bot",
    displayName: "운영 봇",
    kind: "specialist",
    role: "ops_incident",
    soulSha256: sha256Hex("delta"),
    autonomyLevel: 2,
    execTier: 1,
  }).bot;

  return {
    opened,
    db,
    botStore,
    broadcaster,
    broadcastEvents,
    runnerFixture,
    tokens,
    services,
    alpha,
    beta,
    gamma,
    delta,
    close: () => opened.close(),
  };
}

async function callMcpEndpoint(
  handler: (req: Request) => Promise<Response>,
  token: string,
  method: string,
  params: Record<string, unknown> = {},
): Promise<Record<string, unknown>> {
  const res = await handler(
    new Request("http://127.0.0.1:4317/mcp", {
      method: "POST",
      headers: {
        Authorization: `Bearer ${token}`,
        "Content-Type": "application/json",
        Accept: "application/json, text/event-stream",
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    }),
  );
  const raw = await res.text();
  const dataLine = raw
    .split(/\r?\n/)
    .filter((line) => line.startsWith("data: "))
    .map((line) => line.slice(6))
    .pop();
  return JSON.parse(dataLine ?? raw) as Record<string, unknown>;
}

describe("MCP list_bots & dispatch_bot cross-bot handoff", () => {
  it("exposes list_bots and dispatch_bot to orchestrator, pm, and agent roles including bot: MCP tokens", async () => {
    const env = createHandoffEnv();
    try {
      expect(listBots.roles).toEqual(["orchestrator", "pm", "agent"]);
      expect(dispatchBot.roles).toEqual(["orchestrator", "pm", "agent"]);

      const registry = new ToolRegistry(allTools, env.services);
      const botRegistry = createBotBrowserToolRegistry(
        {
          manager: {
            readBotPolicyConfig: () => ({ capabilities: [] }),
          } as unknown as BotBrowserManager,
          db: env.db,
        },
        env.services,
      );
      const mcpHandler = createMcpHandler({
        tokens: env.tokens,
        registry,
        botRegistry,
      });

      const botToken = env.tokens.mint({
        role: "agent",
        sessionId: "bot:bot-alpha:req-mcp-1",
        projectId: null,
      });

      const listed = await callMcpEndpoint(mcpHandler, botToken, "tools/list");
      expect(listed.error).toBeUndefined();
      const listedNames = ((listed.result as { tools: Array<{ name: string }> }).tools ?? []).map(
        (t) => t.name,
      );
      expect(listedNames).toContain("list_bots");
      expect(listedNames).toContain("dispatch_bot");

      const listCall = await callMcpEndpoint(mcpHandler, botToken, "tools/call", {
        name: "list_bots",
        arguments: {},
      });
      const listJson = JSON.parse(
        (listCall.result as { content: Array<{ text: string }> }).content[0]?.text ?? "{}",
      ) as { bots: Array<{ botId: string }> };
      expect(listJson.bots.map((b) => b.botId).sort()).toEqual([
        "bot-alpha",
        "bot-beta",
        "bot-delta",
        "bot-gamma",
      ]);

      const notifyCall = await callMcpEndpoint(mcpHandler, botToken, "tools/call", {
        name: "dispatch_bot",
        arguments: {
          bot: "이메일 봇",
          prompt: "배포 공지 확인 부탁해요",
          mode: "notify",
        },
      });
      const notifyJson = JSON.parse(
        (notifyCall.result as { content: Array<{ text: string }> }).content[0]?.text ?? "{}",
      ) as { dispatched: boolean; mode: string; delivered: boolean; conversationId: string };
      expect(notifyJson.dispatched).toBe(true);
      expect(notifyJson.mode).toBe("notify");
      expect(notifyJson.delivered).toBe(true);
    } finally {
      env.close();
    }
  });

  it("handles question, handoff, and notify modes with persisted toolEvents and realtime broadcasts", async () => {
    const env = createHandoffEnv(async (cmd) => `답변 완료: ${cmd.prompt}`);
    try {
      const pmCtx = {
        role: "pm" as const,
        caller: "mcp" as const,
        signal: new AbortController().signal,
        sessionId: "pm-sess-1",
        projectId: "proj-1",
        services: env.services,
      };

      const questionRes = (await dispatchBot.handler(
        {
          bot: "이메일 봇",
          prompt: "최근 PR 관련 메일 왔어?",
          mode: "question",
          callerBotId: "bot-alpha",
        },
        pmCtx,
      )) as {
        dispatched: boolean;
        mode: string;
        reply: string;
        conversationId: string;
        bot: { botId: string };
      };
      expect(questionRes.dispatched).toBe(true);
      expect(questionRes.mode).toBe("question");
      expect(questionRes.bot.botId).toBe("bot-beta");
      expect(questionRes.reply).toContain("답변 완료:");

      const betaMessages = listBotChatMessages(env.db, questionRes.conversationId);
      const betaAssistant = betaMessages.find((m) => m.role === "assistant");
      expect(betaAssistant?.toolEvents).toHaveLength(1);
      expect(betaAssistant?.toolEvents[0]?.tool).toBe("bot_call_incoming");
      const incomingParsed = JSON.parse(betaAssistant?.toolEvents[0]?.summary ?? "{}") as {
        kind: string;
        mode: string;
        peerBotId: string;
        peerBotName: string;
      };
      expect(incomingParsed).toMatchObject({
        kind: "incoming",
        mode: "question",
        peerBotId: "bot-alpha",
        peerBotName: "코딩 봇",
      });

      const alphaMessages = listBotChatMessages(env.db, "conv_bot-alpha");
      const alphaOutgoing = alphaMessages.find((m) =>
        m.toolEvents.some((e) => e.tool === "bot_call_outgoing"),
      );
      expect(alphaOutgoing?.toolEvents.map((e) => e.tool)).toEqual([
        "bot_call_outgoing",
        "bot_call_reply",
      ]);

      const callsBeforeNotify = env.runnerFixture.calls.length;
      const notifyRes = (await dispatchBot.handler(
        {
          bot: "리서치 봇",
          prompt: "주간 릴리즈가 끝났어요.",
          mode: "notify",
        },
        {
          role: "agent" as const,
          caller: "mcp" as const,
          signal: new AbortController().signal,
          sessionId: "bot:bot-alpha:req-notify",
          projectId: null,
          services: env.services,
        },
      )) as { dispatched: boolean; mode: string; delivered: boolean; conversationId: string };
      expect(notifyRes).toMatchObject({
        dispatched: true,
        mode: "notify",
        delivered: true,
      });
      expect(env.runnerFixture.calls).toHaveLength(callsBeforeNotify);
      const gammaMessages = listBotChatMessages(env.db, notifyRes.conversationId);
      expect(gammaMessages.some((m) => m.toolEvents[0]?.tool === "bot_call_incoming")).toBe(true);

      const handoffRes = (await dispatchBot.handler(
        {
          bot: "운영 봇",
          prompt: "에러 로그 원인 추적해 줘",
          mode: "handoff",
        },
        {
          role: "agent" as const,
          caller: "mcp" as const,
          signal: new AbortController().signal,
          sessionId: "bot:bot-alpha:req-handoff",
          projectId: null,
          services: env.services,
        },
      )) as {
        dispatched: boolean;
        mode: string;
        accepted: boolean;
        conversationId: string;
        message: string;
      };
      expect(handoffRes).toMatchObject({
        dispatched: true,
        mode: "handoff",
        accepted: true,
        message: "운영 봇에게 일을 넘겼습니다. 결과는 해당 봇 채팅에 표시됩니다.",
      });
      const deltaMessagesImmediate = listBotChatMessages(env.db, handoffRes.conversationId);
      expect(
        deltaMessagesImmediate.some((m) => m.toolEvents[0]?.tool === "bot_call_incoming"),
      ).toBe(true);

      await new Promise((resolve) => setTimeout(resolve, 40));
      const deltaMessagesAfter = listBotChatMessages(env.db, handoffRes.conversationId);
      expect(
        deltaMessagesAfter.some((m) => m.role === "assistant" && m.content.includes("답변 완료")),
      ).toBe(true);
      expect(env.broadcastEvents.some((e) => e.type === "bot.chat.done")).toBe(true);
    } finally {
      env.close();
    }
  });

  it("enforces self-call, cycle, and MAX_BOT_CALL_DEPTH=3 loop guards", async () => {
    const env = createHandoffEnv();
    try {
      const botAlphaCtx = {
        role: "agent" as const,
        caller: "mcp" as const,
        signal: new AbortController().signal,
        sessionId: "bot:bot-alpha:req-loop",
        projectId: null,
        services: env.services,
      };

      await expect(
        dispatchBot.handler(
          { bot: "코딩 봇", prompt: "자기 자신 호출", mode: "question" },
          botAlphaCtx,
        ),
      ).rejects.toThrow(/bot_call_self_rejected/);

      await expect(
        dispatchBot.handler(
          {
            bot: "이메일 봇",
            prompt: "순환 호출",
            mode: "question",
            callChain: ["bot-alpha", "bot-beta"],
          },
          botAlphaCtx,
        ),
      ).rejects.toThrow(/bot_call_cycle_rejected/);

      await expect(
        dispatchBot.handler(
          {
            bot: "운영 봇",
            prompt: "깊이 초과 호출",
            mode: "question",
            callChain: ["bot-alpha", "bot-beta", "bot-gamma"],
          },
          {
            role: "agent" as const,
            caller: "mcp" as const,
            signal: new AbortController().signal,
            sessionId: "bot:bot-gamma:req-depth",
            projectId: null,
            services: env.services,
          },
        ),
      ).rejects.toThrow(/bot_call_depth_exceeded/);
    } finally {
      env.close();
    }
  });
});
