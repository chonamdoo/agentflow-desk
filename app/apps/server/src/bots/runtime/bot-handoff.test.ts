import { createHash } from "node:crypto";
import type {
  BotChatToolEventPayload,
  BotRealtimeEvent,
  ProviderCapabilities,
  ProviderInfo,
  RunnerCommandName,
  RunnerCommandOf,
  RunnerCommandResult,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { openDatabase } from "../../db/client";
import { EventStore } from "../../events/store";
import { createBotRealtimeBroadcaster } from "../../realtime/bot-events";
import type { RunnerPort } from "../../services/runner-port";
import { listBotChatMessages } from "../core/bot-chat-store";
import { BotStore } from "../core/bot-store";
import { executeBotChatTurn } from "./bot-chat-runtime";
import {
  type BotModelExecutionRequest,
  type BotModelExecutor,
  createRunnerBotModelExecutor,
} from "./bot-live-run";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeCaps(mcp: boolean): ProviderCapabilities {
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

function createProviderRunner(
  providerId: string,
  mcp: boolean,
): {
  readonly runner: RunnerPort;
  readonly commands: Array<RunnerCommandOf<"provider.oneShot">>;
  readonly mintedClaims: Array<{ role: string; sessionId: string; projectId: string | null }>;
} {
  const commands: Array<RunnerCommandOf<"provider.oneShot">> = [];
  const mintedClaims: Array<{ role: string; sessionId: string; projectId: string | null }> = [];
  const runner: RunnerPort = {
    isConnected: () => true,
    runnerId: () => "runner-provider-test",
    providers: () => [
      {
        id: providerId,
        displayName: providerId,
        capabilities: makeCaps(mcp),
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
        commands.push(cmd);
        return {
          text: `ok:${providerId}`,
          model: `${providerId}-default`,
        } as RunnerCommandResult<N>;
      }
      throw new Error(`Unexpected command: ${command.name}`);
    },
  };
  return { runner, commands, mintedClaims };
}

function setupBotRuntimeEnv() {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botStore = new BotStore(db);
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

  const codingBot = botStore.createBot({
    botId: "bot-coding",
    slug: "coding-bot",
    displayName: "코딩 봇",
    kind: "specialist",
    role: "coding_coordinator",
    soulSha256: sha256Hex("coding"),
    autonomyLevel: 1,
    execTier: 1,
  }).bot;

  const emailBot = botStore.createBot({
    botId: "bot-email",
    slug: "email-bot",
    displayName: "이메일 봇",
    kind: "specialist",
    role: "inbox",
    soulSha256: sha256Hex("email"),
    autonomyLevel: 1,
    execTier: 1,
  }).bot;

  const prBot = botStore.createBot({
    botId: "bot-pr",
    slug: "pr-bot",
    displayName: "PR 리뷰 봇",
    kind: "specialist",
    role: "coding",
    soulSha256: sha256Hex("pr"),
    autonomyLevel: 1,
    execTier: 1,
  }).bot;

  return {
    opened,
    db,
    botStore,
    broadcaster,
    broadcastEvents,
    codingBot,
    emailBot,
    prBot,
    close: () => opened.close(),
  };
}

describe("bot-to-bot handoff across MCP (OpenCode) and non-MCP host tool_call providers", () => {
  it("gates optionalMcpTools cleanly by provider mcp capability (OpenCode mcp:true vs Ollama mcp:false)", async () => {
    const env = setupBotRuntimeEnv();
    try {
      const openCodeFixture = createProviderRunner("opencode", true);
      const openCodeExecutor = createRunnerBotModelExecutor(openCodeFixture.runner, {
        mcpTokens: {
          mint: (claims) => {
            openCodeFixture.mintedClaims.push(claims);
            return "cdm_opencode_token";
          },
          revoke: () => undefined,
        },
      });
      await openCodeExecutor?.execute({
        bot: env.codingBot,
        binding: null,
        prompt: "동료 봇에게 물어봐",
        allowedMcpTools: [],
        optionalMcpTools: ["list_bots", "dispatch_bot"],
      });
      expect(openCodeFixture.commands[0]?.allowedMcpTools).toEqual(["list_bots", "dispatch_bot"]);
      expect(openCodeFixture.mintedClaims[0]?.sessionId).toMatch(/^bot:bot-coding:/);

      const dryRunOut = await openCodeExecutor?.execute({
        bot: env.codingBot,
        binding: null,
        prompt: "Dry run",
        allowedMcpTools: [],
      });
      expect(dryRunOut).toBe("ok:opencode");
      expect(openCodeFixture.commands[1]?.allowedMcpTools).toEqual([]);
      expect(openCodeFixture.mintedClaims).toHaveLength(1);

      const ollamaFixture = createProviderRunner("ollama", false);
      const ollamaExecutor = createRunnerBotModelExecutor(ollamaFixture.runner, {
        mcpTokens: {
          mint: (claims) => {
            ollamaFixture.mintedClaims.push(claims);
            return "cdm_ollama_should_not_mint";
          },
          revoke: () => undefined,
        },
      });
      const ollamaOut = await ollamaExecutor?.execute({
        bot: env.codingBot,
        binding: null,
        prompt: "로컬 모델 협업",
        allowedMcpTools: [],
        optionalMcpTools: ["list_bots", "dispatch_bot"],
      });
      expect(ollamaOut).toBe("ok:ollama");
      expect(ollamaFixture.commands[0]?.allowedMcpTools).toEqual([]);
      expect(ollamaFixture.mintedClaims).toHaveLength(0);

      await expect(
        ollamaExecutor?.execute({
          bot: env.codingBot,
          binding: null,
          prompt: "Explicit MCP required",
          allowedMcpTools: ["browser.open"],
        }),
      ).rejects.toMatchObject({ code: "capability_unavailable" });
    } finally {
      env.close();
    }
  });

  it("injects peer bot collaboration prompt and executes list_bots + dispatch_bot via host tool_call without owner approval", async () => {
    const env = setupBotRuntimeEnv();
    try {
      const seenRequests: BotModelExecutionRequest[] = [];
      const executor: BotModelExecutor = {
        async execute(req) {
          seenRequests.push(req);
          if (req.bot.botId === env.codingBot.botId) {
            if (req.prompt.includes("[Host tool result for list_bots]")) {
              return [
                "```tool_call",
                JSON.stringify({
                  tool: "dispatch_bot",
                  args: {
                    bot: "이메일 봇",
                    prompt: "PR #12 관련 답장 메일이 있나요?",
                    mode: "question",
                  },
                }),
                "```",
              ].join("\n");
            }
            if (req.prompt.includes("[Host tool result for dispatch_bot]")) {
              return "이메일 봇 확인 결과, PR #12 리뷰 답장이 도착해 있습니다.";
            }
            return '```tool_call\n{"tool":"list_bots","args":{}}\n```';
          }
          if (req.bot.botId === env.emailBot.botId) {
            return "네, PR #12 리뷰 답장 메일이 오늘 10시에 왔습니다.";
          }
          return "기본 응답";
        },
      };

      const res = await executeBotChatTurn({
        db: env.db,
        botId: env.codingBot.botId,
        prompt: "@이메일 봇 한테 PR #12 메일 왔는지 물어보고 답해줘",
        actorId: "owner-1",
        language: "ko",
        modelExecutor: executor,
        broadcaster: env.broadcaster,
      });

      expect(res.ok).toBe(true);
      if (!res.ok) return;
      expect(res.statusCode).toBe("completed");
      expect(res.assistantMessage.content).toContain("PR #12 리뷰 답장이 도착해 있습니다");

      const firstInstructions = seenRequests[0]?.instructionsMd ?? "";
      expect(firstInstructions).toContain("동료 봇 협업 (질문 / 일 넘기기 / 소식 전달)");
      expect(firstInstructions).toContain("이메일 봇");
      expect(firstInstructions).toContain("PR 리뷰 봇");
      expect(firstInstructions).not.toContain("코딩 봇 (slug: coding-bot");

      const toolEvents = res.assistantMessage.toolEvents as readonly BotChatToolEventPayload[];
      expect(toolEvents.map((e) => e.tool)).toEqual([
        "list_bots",
        "bot_call_outgoing",
        "bot_call_reply",
      ]);
      const outgoingMeta = JSON.parse(toolEvents[1]?.summary ?? "{}") as {
        kind: string;
        mode: string;
        peerBotId: string;
        peerBotName: string;
        peerAvatar: string;
        promptPreview: string;
        replyPreview: string;
      };
      expect(outgoingMeta).toMatchObject({
        kind: "outgoing",
        mode: "question",
        peerBotId: env.emailBot.botId,
        peerBotName: "이메일 봇",
        peerAvatar: "email-bot",
      });
      expect(outgoingMeta.replyPreview).toContain("PR #12 리뷰 답장");

      const emailMessages = listBotChatMessages(env.db, `conv_${env.emailBot.botId}`);
      const emailAssistant = emailMessages.find((m) => m.role === "assistant");
      expect(emailAssistant?.toolEvents[0]?.tool).toBe("bot_call_incoming");
    } finally {
      env.close();
    }
  });

  it("supports coding bot <-> coding bot handoff and rejects self/cycle loops via host tool_call", async () => {
    const env = setupBotRuntimeEnv();
    try {
      const executor: BotModelExecutor = {
        async execute(req) {
          if (req.bot.botId === env.codingBot.botId) {
            if (req.prompt.includes("자기 호출 테스트")) {
              if (req.prompt.includes("[Host tool result for dispatch_bot]")) {
                return "자기 자신은 호출할 수 없습니다.";
              }
              return [
                "```tool_call",
                JSON.stringify({
                  tool: "dispatch_bot",
                  args: { bot: "코딩 봇", prompt: "loop", mode: "question" },
                }),
                "```",
              ].join("\n");
            }
            if (req.prompt.includes("PR 리뷰 봇에게 넘겨")) {
              if (req.prompt.includes("[Host tool result for dispatch_bot]")) {
                return "PR 리뷰 봇에게 리뷰 작업을 넘겼습니다.";
              }
              return [
                "```tool_call",
                JSON.stringify({
                  tool: "dispatch_bot",
                  args: { bot: "PR 리뷰 봇", prompt: "PR #88 diff 점검", mode: "handoff" },
                }),
                "```",
              ].join("\n");
            }
          }
          if (req.bot.botId === env.prBot.botId) {
            if (req.prompt.includes("[Host tool result for dispatch_bot]")) {
              return "순환 호출이 차단되어 단독으로 검토를 마쳤습니다.";
            }
            return [
              "```tool_call",
              JSON.stringify({
                tool: "dispatch_bot",
                args: { bot: "코딩 봇", prompt: "다시 확인", mode: "question" },
              }),
              "```",
            ].join("\n");
          }
          return "완료";
        },
      };

      const selfRes = await executeBotChatTurn({
        db: env.db,
        botId: env.codingBot.botId,
        prompt: "자기 호출 테스트",
        actorId: "owner-1",
        modelExecutor: executor,
        broadcaster: env.broadcaster,
      });
      expect(selfRes.ok).toBe(true);
      if (selfRes.ok) {
        expect(selfRes.assistantMessage.toolEvents[0]?.status).toBe("failed");
      }

      const handoffRes = await executeBotChatTurn({
        db: env.db,
        botId: env.codingBot.botId,
        prompt: "@PR 리뷰 봇에게 넘겨줘",
        actorId: "owner-1",
        modelExecutor: executor,
        broadcaster: env.broadcaster,
      });
      expect(handoffRes.ok).toBe(true);
      if (handoffRes.ok) {
        expect(handoffRes.assistantMessage.toolEvents[0]?.tool).toBe("bot_call_outgoing");
        expect(handoffRes.assistantMessage.toolEvents[0]?.status).toBe("allowed");
      }

      await new Promise((resolve) => setTimeout(resolve, 60));
      const prMessages = listBotChatMessages(env.db, `conv_${env.prBot.botId}`);
      const prAssistant = prMessages.find((m) => m.role === "assistant");
      expect(prAssistant?.content).toContain("순환 호출이 차단");
    } finally {
      env.close();
    }
  });
});
