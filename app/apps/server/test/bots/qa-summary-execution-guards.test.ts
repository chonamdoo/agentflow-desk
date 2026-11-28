import { createHash } from "node:crypto";
import type { IncomingMessage } from "node:http";
import { Readable } from "node:stream";
import {
  defaultSettings,
  type ProviderCapabilities,
  type RunnerCommandOf,
  type Settings,
} from "@codeden/contracts";
import type { BotRecord } from "@codeden/contracts/bots";
import { describe, expect, it, vi } from "vitest";
import { BotStore } from "../../src/bots/core/bot-store";
import { FakeHarness } from "../../src/bots/harness/fake-harness";
import {
  BotModelExecutionError,
  createFakeHarnessModelExecutor,
  createRunnerBotModelExecutor,
  resolveBotAllowedMcpTools,
} from "../../src/bots/runtime/bot-live-run";
import {
  createHttpTextBotModelExecutor,
  HttpTextExecutionError,
} from "../../src/bots/runtime/http-text-executor";
import { openDatabase } from "../../src/db/client";
import { RunnerCommandError } from "../../src/runner/client";
import { QuotaCooldownRegistry } from "../../src/services/routing/quota-cooldown";
import type { QuotaFailoverCoordinator } from "../../src/services/routing/quota-failover";
import type { RunnerPort } from "../../src/services/runner-port";
import { MemorySecretStore } from "../../src/services/secrets";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeCaps(overrides: Partial<ProviderCapabilities> = {}): ProviderCapabilities {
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
    mcp: true,
    skills: false,
    oneShot: true,
    ...overrides,
  };
}

function makeBot(botId = "bot-qa-guard-1"): BotRecord {
  return {
    botId,
    slug: botId,
    displayName: "QA Guard Bot",
    kind: "specialist",
    role: "qa-analyst",
    soulSha256: sha256Hex(botId),
    autonomyLevel: 1,
    execTier: 1,
    bindingId: null,
    policyEpoch: 1,
    state: "active",
    parentBotId: null,
    expiresAt: null,
    createdAt: 1_700_000_000_000,
    updatedAt: 1_700_000_000_000,
  };
}

function insertCatalogSkillRow(
  db: ReturnType<typeof openDatabase>["client"],
  opts: {
    readonly botId: string;
    readonly skillId: string;
    readonly allowedTools: readonly string[];
  },
): void {
  db.prepare(
    `INSERT INTO bot_skill_catalog (
      bot_id, skill_id, git_commit, tree_sha256, name, description,
      triggers_json, allowed_tools_json, version, manifest_json,
      instructions_bytes, origin, pinned_by, pinned_at
    ) VALUES (?, ?, ?, ?, ?, ?, '[]', ?, '1.0.0', '[]', 32, 'owner', 'owner', 1000)`,
  ).run(
    opts.botId,
    opts.skillId,
    "a".repeat(40),
    sha256Hex(opts.skillId),
    opts.skillId,
    `${opts.skillId} description`,
    JSON.stringify(opts.allowedTools),
  );
}

describe("QA summary execution guards (X10-X13, N1-N2)", () => {
  it("X10: checks requiredCapabilities inside runAttempt on fallback switch and fails with capability_unavailable and 0 fallback calls", async () => {
    const invokedProviders: string[] = [];
    const runner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "runner-x10",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: makeCaps({ textOnlyOneShot: true }),
          models: [{ id: "haiku", label: "Haiku", efforts: [], isDefault: true }],
        },
        {
          id: "codex",
          displayName: "Codex",
          capabilities: makeCaps({ textOnlyOneShot: false }),
          models: [{ id: "gpt-5", label: "GPT-5", efforts: [], isDefault: true }],
        },
      ],
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      request: vi.fn(async (cmd) => {
        if (cmd.name === "provider.oneShot") {
          invokedProviders.push(cmd.providerId);
          if (cmd.providerId === "claude") {
            throw new RunnerCommandError("usage_limit", "claude exhausted", "usage_limit");
          }
          return { text: "unexpected-fallback-success", model: "gpt-5" };
        }
        return {};
      }) as unknown as RunnerPort["request"],
    };

    const settings: Settings = {
      ...defaultSettings(),
      providers: {
        ...defaultSettings().providers,
        autoSwitchOnLimit: true,
      },
    };

    const failoverCoordinator = {
      isEnabledFor: () => true,
      isCandidateHealthy: () => true,
      recordExhausted: () =>
        new QuotaCooldownRegistry().markLimited("default:claude", "claude", null, 60_000),
      emitFailoverEvent: () => {},
      orderedCandidates: () => [],
      pickNextHealthy: () => null,
      pickAfPreStartProvider: () => ({ providerId: "claude", switched: false }),
      async runWithFailover<T>(opts: {
        readonly execute: (candidate: {
          readonly providerId: string;
          readonly accountId: string;
          readonly accountLabel: string;
          readonly model?: string;
        }) => Promise<T>;
      }): Promise<T> {
        try {
          return await opts.execute({
            providerId: "claude",
            accountId: "default:claude",
            accountLabel: "Claude",
            model: "haiku",
          });
        } catch {
          return await opts.execute({
            providerId: "codex",
            accountId: "default:codex",
            accountLabel: "Codex",
            model: "gpt-5",
          });
        }
      },
    } as unknown as QuotaFailoverCoordinator;

    const executor = createRunnerBotModelExecutor(runner, {
      settings: () => settings,
      quotaFailover: failoverCoordinator,
    });
    expect(executor).toBeDefined();

    await expect(
      executor?.execute({
        bot: makeBot(),
        binding: {
          harness: "claude",
          model: "haiku",
          authMode: "host_cli_login",
          endpoint: null,
        },
        prompt: "Summarize QA",
        requiredCapabilities: ["textOnlyOneShot"],
        toolMode: "none",
        allowedMcpTools: [],
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(BotModelExecutionError);
      expect((err as BotModelExecutionError).code).toBe("capability_unavailable");
      return true;
    });

    expect(invokedProviders).toEqual(["claude"]);
    expect(invokedProviders).not.toContain("codex");

    await expect(
      executor?.execute({
        bot: makeBot(),
        binding: {
          harness: "codex",
          model: "gpt-5",
          authMode: "host_cli_login",
          endpoint: null,
        },
        prompt: "Summarize QA",
        requiredCapabilities: ["textOnlyOneShot"],
        toolMode: "none",
        allowedMcpTools: [],
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(BotModelExecutionError);
      expect((err as BotModelExecutionError).code).toBe("capability_unavailable");
      return true;
    });

    expect(invokedProviders).toEqual(["claude"]);
  });

  it("X11: forwards toolMode='none' to runner provider.oneShot and mints 0 MCP tokens even when optionalMcpTools are present", async () => {
    const recordedCommands: Array<RunnerCommandOf<"provider.oneShot">> = [];
    const mintSpy = vi.fn(() => "cdm_should_never_mint");
    const revokeSpy = vi.fn();

    const runner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "runner-x11",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: makeCaps({ mcp: true, textOnlyOneShot: true }),
          models: [{ id: "haiku", label: "Haiku", efforts: [], isDefault: true }],
        },
      ],
      mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
      waitForConnection: async () => true,
      request: vi.fn(async (cmd) => {
        if (cmd.name === "provider.oneShot") {
          recordedCommands.push(cmd);
          return { text: "qa-turn-raw-output", model: "haiku" };
        }
        return {};
      }) as unknown as RunnerPort["request"],
    };

    const executor = createRunnerBotModelExecutor(runner, {
      mcpTokens: { mint: mintSpy, revoke: revokeSpy },
    });
    expect(executor).toBeDefined();

    const out = await executor?.execute({
      bot: makeBot(),
      binding: {
        harness: "claude",
        model: "haiku",
        authMode: "host_cli_login",
        endpoint: null,
      },
      prompt: "Summarize QA run",
      requiredCapabilities: ["textOnlyOneShot"],
      toolMode: "none",
      allowedMcpTools: [],
      optionalMcpTools: ["list_bots", "dispatch_bot"],
    });

    expect(out).toBe("qa-turn-raw-output");
    expect(mintSpy).not.toHaveBeenCalled();
    expect(revokeSpy).not.toHaveBeenCalled();
    expect(recordedCommands).toHaveLength(1);
    expect(recordedCommands[0]?.toolMode).toBe("none");
    expect(recordedCommands[0]?.allowedMcpTools).toEqual([]);
    expect((recordedCommands[0] as { mcpToken?: string }).mcpToken).toBeUndefined();

    await expect(
      executor?.execute({
        bot: makeBot(),
        binding: {
          harness: "claude",
          model: "haiku",
          authMode: "host_cli_login",
          endpoint: null,
        },
        prompt: "Try tools with toolMode none",
        toolMode: "none",
        allowedMcpTools: ["docs.read"],
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(BotModelExecutionError);
      expect((err as BotModelExecutionError).code).toBe("capability_unavailable");
      return true;
    });
    expect(recordedCommands).toHaveLength(1);
    expect(mintSpy).not.toHaveBeenCalled();
  });

  it("X12: HTTP text executor accepts textOnlyOneShot with zero tool declarations and rejects unknown capabilities or non-empty allowedMcpTools", async () => {
    const sentBodies: Array<Record<string, unknown>> = [];
    const executor = createHttpTextBotModelExecutor({
      secrets: new MemorySecretStore(),
      settings: () => ({ providers: { httpEndpointHosts: [] } }),
      transport: (req) => {
        sentBodies.push(JSON.parse(String(req.body)) as Record<string, unknown>);
        const stream = Readable.from([
          Buffer.from(
            JSON.stringify({
              model: "local-llama",
              choices: [{ message: { role: "assistant", content: "HTTP text-only ok" } }],
            }),
            "utf8",
          ),
        ]) as IncomingMessage;
        stream.statusCode = 200;
        stream.headers = { "content-type": "application/json" };
        return {
          response: Promise.resolve(stream),
          destroy: () => stream.destroy(),
        };
      },
    });

    const baseBinding = {
      harness: "ollama",
      model: "local-llama",
      authMode: "none",
      endpoint: "http://127.0.0.1:11434/v1",
    } as const;

    const reply = await executor.execute({
      bot: makeBot(),
      binding: baseBinding,
      prompt: "Summarize QA",
      requiredCapabilities: ["textOnlyOneShot"],
      toolMode: "none",
      allowedMcpTools: [],
    });

    expect(reply).toBe("HTTP text-only ok");
    expect(sentBodies).toHaveLength(1);
    expect(Object.keys(sentBodies[0] ?? {}).sort()).toEqual(["messages", "model"]);
    expect(sentBodies[0]?.tools).toBeUndefined();
    expect(sentBodies[0]?.tool_choice).toBeUndefined();
    expect(sentBodies[0]?.functions).toBeUndefined();
    expect(sentBodies[0]?.function_call).toBeUndefined();

    for (const badReq of [
      { requiredCapabilities: ["unknownCapability"] },
      { requiredCapabilities: ["mcp"] },
      { requiredCapabilities: ["textOnlyOneShot", "skills"] },
      { requiredCapabilities: ["textOnlyOneShot"], allowedMcpTools: ["docs.read"] },
    ]) {
      await expect(
        executor.execute({
          bot: makeBot(),
          binding: baseBinding,
          prompt: "Should fail closed",
          ...badReq,
        }),
      ).rejects.toSatisfy((err: unknown) => {
        expect(err).toBeInstanceOf(HttpTextExecutionError);
        expect((err as HttpTextExecutionError).code).toBe("capability_unavailable");
        return true;
      });
    }

    expect(sentBodies).toHaveLength(1);
  });

  it("X13: FakeHarness rejects unallowed tool_call before invoking onToolCall callback", async () => {
    const harness = new FakeHarness();
    const onToolCall = vi.fn(async () => ({ ok: true }));
    const executor = createFakeHarnessModelExecutor({
      harness,
      availableCapabilities: { textOnlyOneShot: true, mcp: true },
      scriptEvents: [
        {
          type: "tool_call",
          toolName: "read_project_file",
          args: { projectId: "proj-a", relativePath: "README.md" },
          sideEffect: false,
          tokens: 5,
        },
        {
          type: "assistant_text",
          text: "should not reach",
          tokens: 5,
        },
      ],
      onToolCall,
    });

    await expect(
      executor.execute({
        bot: makeBot(),
        binding: {
          harness: "claude",
          model: "haiku",
          authMode: "host_cli_login",
          endpoint: null,
        },
        prompt: "Summarize QA",
        requiredCapabilities: ["textOnlyOneShot"],
        toolMode: "none",
        allowedMcpTools: [],
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(BotModelExecutionError);
      expect((err as BotModelExecutionError).code).toBe("capability_unavailable");
      return true;
    });

    expect(onToolCall).not.toHaveBeenCalled();
  });

  it("N1 & N2: installing qa-summary + qa.read leaves non-skill MCP tools unchanged across normal, explicit-pin, empty-pin, and synthetic legacy '*' pin bots (I7)", () => {
    const opened = openDatabase(":memory:");
    try {
      const db = opened.client;
      const botStore = new BotStore(db);

      const installQaSummaryAndQaRead = (botId: string) => {
        db.prepare(
          "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES (?, ?, ?)",
        ).run(botId, "qa.read", JSON.stringify({ allRegistered: true }));
        insertCatalogSkillRow(db, {
          botId,
          skillId: "qa-summary",
          allowedTools: ["get_qa_request"],
        });
      };

      const botNormal = botStore.createBot({
        botId: "bot-n1-normal",
        slug: "bot-n1-normal",
        displayName: "N1 Normal",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("n1-normal"),
        autonomyLevel: 1,
        execTier: 1,
        capabilities: [{ capability: "metrics.query", scopeJson: "{}" }],
      }).bot;
      const botNoCaps = botStore.createBot({
        botId: "bot-n1-empty",
        slug: "bot-n1-empty",
        displayName: "N1 Empty",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("n1-empty"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;

      const beforeNormal = resolveBotAllowedMcpTools(db, botNormal.botId);
      const beforeNoCaps = resolveBotAllowedMcpTools(db, botNoCaps.botId);
      expect(beforeNormal).toEqual(["metrics.query"]);
      expect(beforeNoCaps).toEqual([]);

      installQaSummaryAndQaRead(botNormal.botId);
      installQaSummaryAndQaRead(botNoCaps.botId);

      expect(resolveBotAllowedMcpTools(db, botNormal.botId)).toEqual(beforeNormal);
      expect(resolveBotAllowedMcpTools(db, botNoCaps.botId)).toEqual(beforeNoCaps);

      const botExplicitPin = botStore.createBot({
        botId: "bot-n2-explicit",
        slug: "bot-n2-explicit",
        displayName: "N2 Explicit Pin",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("n2-explicit"),
        autonomyLevel: 1,
        execTier: 1,
        capabilities: [
          { capability: "metrics.query", scopeJson: "{}" },
          { capability: "logs.read", scopeJson: "{}" },
        ],
      }).bot;
      insertCatalogSkillRow(db, {
        botId: botExplicitPin.botId,
        skillId: "explicit-skill",
        allowedTools: ["metrics.query"],
      });

      const botEmptyPin = botStore.createBot({
        botId: "bot-n2-empty-pin",
        slug: "bot-n2-empty-pin",
        displayName: "N2 Empty Pin",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("n2-empty-pin"),
        autonomyLevel: 1,
        execTier: 1,
        capabilities: [
          { capability: "metrics.query", scopeJson: "{}" },
          { capability: "logs.read", scopeJson: "{}" },
        ],
      }).bot;
      insertCatalogSkillRow(db, {
        botId: botEmptyPin.botId,
        skillId: "empty-pin-skill",
        allowedTools: [],
      });

      const botWildcardPin = botStore.createBot({
        botId: "bot-n2-wildcard-pin",
        slug: "bot-n2-wildcard-pin",
        displayName: "N2 Wildcard Pin",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("n2-wildcard-pin"),
        autonomyLevel: 1,
        execTier: 1,
        capabilities: [{ capability: "*", scopeJson: "{}" }],
      }).bot;
      insertCatalogSkillRow(db, {
        botId: botWildcardPin.botId,
        skillId: "legacy-wildcard-skill",
        allowedTools: ["*"],
      });

      const beforeExplicit = resolveBotAllowedMcpTools(db, botExplicitPin.botId);
      const beforeEmptyPin = resolveBotAllowedMcpTools(db, botEmptyPin.botId);
      const beforeWildcardPin = resolveBotAllowedMcpTools(db, botWildcardPin.botId);
      expect(beforeExplicit).toEqual(["metrics.query"]);
      expect(beforeEmptyPin).toEqual(["logs.read", "metrics.query"]);
      expect(beforeWildcardPin).toEqual(["*"]);

      installQaSummaryAndQaRead(botExplicitPin.botId);
      installQaSummaryAndQaRead(botEmptyPin.botId);
      installQaSummaryAndQaRead(botWildcardPin.botId);

      expect(resolveBotAllowedMcpTools(db, botExplicitPin.botId)).toEqual(beforeExplicit);
      expect(resolveBotAllowedMcpTools(db, botEmptyPin.botId)).toEqual(beforeEmptyPin);
      expect(resolveBotAllowedMcpTools(db, botWildcardPin.botId)).toEqual(beforeWildcardPin);
      expect(resolveBotAllowedMcpTools(db, botWildcardPin.botId, ["get_qa_request"])).toEqual([]);
      expect(resolveBotAllowedMcpTools(db, botWildcardPin.botId, ["qa.read"])).toEqual([]);
    } finally {
      opened.close();
    }
  });
});
