import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { McpServerTestResult, RunnerCommand } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../../bots/core/bot-store";
import { classifyAction, decide } from "../../bots/policy/policy-engine";
import { openDatabase } from "../../db/client";
import { SettingsStore } from "../../settings-store";
import { AgentConfigService } from "../agent-config/agent-config-service";
import type { ProjectService } from "../projects/project-service";
import type { SessionRepo } from "../sessions/repo";
import {
  computeToolManifestSha256,
  McpMarketplaceService,
  withInstallerFaultsForTest,
} from "./installer-service";
import { McpVaultStore } from "./vault-store";

describe("McpMarketplaceService", () => {
  const dirs: string[] = [];

  function setup(opts: { hostMode?: () => "normal" | "boot-hold" | "quarantine" } = {}) {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-mcp-inst-"));
    dirs.push(dir);
    const userHome = join(dir, "user-home");
    mkdirSync(userHome, { recursive: true });
    const database = openDatabase(":memory:");
    const botStore = new BotStore(":memory:");
    const settings = new SettingsStore(join(dir, "settings.json"));
    const vault = new McpVaultStore({ homeDir: dir, hostId: "host-test" });

    const sentCommands: RunnerCommand[] = [];
    let nextTestResult: McpServerTestResult = {
      ok: true,
      durationMs: 12,
      server: { name: "github", version: "2025.4.8" },
      protocolVersion: "2025-11-25",
      toolCount: 1,
      morePages: false,
      tools: [{ name: "get_issue", description: "Reads GitHub issue" }],
    };

    const agentConfig = new AgentConfigService({
      home: userHome,
      projects: { get: () => ({ id: "p1", path: dir }) } as unknown as ProjectService,
      repo: {} as SessionRepo,
      backupDir: join(dir, "backups"),
      disabledHooksFile: join(dir, "disabled-hooks.json"),
      mcpProxyUrl: () => null,
      runner: {
        request: async (cmd) => {
          sentCommands.push(cmd as RunnerCommand);
          return nextTestResult as never;
        },
      },
      reportedCommands: () => null,
    });

    const service = new McpMarketplaceService({
      db: database.db,
      botDb: botStore.db,
      vault,
      runner: {
        request: async (cmd) => {
          sentCommands.push(cmd as RunnerCommand);
          return nextTestResult as never;
        },
      },
      settings,
      agentConfig,
      getHostMode: opts.hostMode,
      ssrfOptions: {
        resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      },
    });

    return {
      dir,
      userHome,
      database,
      botStore,
      vault,
      service,
      sentCommands,
      setTestResult: (r: McpServerTestResult) => {
        nextTestResult = r;
      },
    };
  }

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("enforces two-step preview -> CAS confirmation, single-use intent, and zero plaintext in DB/native files", async () => {
    const ctx = setup();
    try {
      const bot = ctx.botStore.createBot({
        slug: "mcp-helper-bot",
        displayName: "MCP Helper",
        kind: "specialist",
        role: "helper",
        soulSha256: "a".repeat(64),
      }).bot;

      const preview = ctx.service.preview({
        catalogId: "slack",
        configValues: {},
        targetProviders: ["claude", "codex", "agy"],
        targetBotIds: [bot.botId],
      });
      expect(preview.intentHash).toMatch(/^[0-9a-f]{64}$/);
      expect(ctx.sentCommands).toHaveLength(0);

      await expect(
        ctx.service.install({
          intentId: preview.intentId,
          expectedIntentHash: preview.intentHash,
          confirmedByOwner: false,
          secrets: {
            SLACK_BOT_TOKEN: "xoxb-synth-secret-112233",
            SLACK_TEAM_ID: "T99887766",
          },
          syncNativeFiles: true,
        }),
      ).rejects.toMatchObject({ code: "unconfirmed_install", status: 403 });

      await expect(
        ctx.service.install({
          intentId: preview.intentId,
          expectedIntentHash: "0".repeat(64),
          confirmedByOwner: true,
          secrets: {
            SLACK_BOT_TOKEN: "xoxb-synth-secret-112233",
            SLACK_TEAM_ID: "T99887766",
          },
          syncNativeFiles: true,
        }),
      ).rejects.toMatchObject({ code: "intent_hash_mismatch", status: 409 });

      const installed = await ctx.service.install({
        intentId: preview.intentId,
        expectedIntentHash: preview.intentHash,
        confirmedByOwner: true,
        secrets: {
          SLACK_BOT_TOKEN: "xoxb-synth-secret-112233",
          SLACK_TEAM_ID: "T99887766",
        },
        syncNativeFiles: true,
      });

      expect(installed.installId).toBe("slack");
      expect(installed.vaultRefs).toEqual({
        SLACK_BOT_TOKEN: "vault:mcp.slack.SLACK_BOT_TOKEN",
        SLACK_TEAM_ID: "vault:mcp.slack.SLACK_TEAM_ID",
      });
      expect(JSON.stringify(installed)).not.toContain("xoxb-synth-secret-112233");

      const claudeJson = readFileSync(join(ctx.userHome, ".claude.json"), "utf8");
      expect(claudeJson).toContain("${SLACK_BOT_TOKEN}");
      expect(claudeJson).not.toContain("xoxb-synth-secret-112233");

      const codexToml = readFileSync(join(ctx.userHome, ".codex", "config.toml"), "utf8");
      expect(codexToml).toContain("${SLACK_BOT_TOKEN}");
      expect(codexToml).not.toContain("xoxb-synth-secret-112233");

      const runtimeConfigs = await ctx.service.resolveRuntimeMcpForProvider("agy");
      expect(runtimeConfigs).toEqual([
        {
          transport: "stdio",
          name: "slack",
          command: "npx",
          args: ["-y", "@modelcontextprotocol/server-slack@2025.4.25"],
          env: {
            SLACK_BOT_TOKEN: "xoxb-synth-secret-112233",
            SLACK_TEAM_ID: "T99887766",
          },
        },
      ]);

      await expect(
        ctx.service.install({
          intentId: preview.intentId,
          expectedIntentHash: preview.intentHash,
          confirmedByOwner: true,
          secrets: {
            SLACK_BOT_TOKEN: "xoxb-synth-secret-112233",
            SLACK_TEAM_ID: "T99887766",
          },
          syncNativeFiles: false,
        }),
      ).rejects.toMatchObject({ code: "intent_already_consumed", status: 409 });

      const updatedBot = ctx.botStore.getBot(bot.botId);
      expect(updatedBot?.policyEpoch).toBe(2);
    } finally {
      ctx.database.close();
      ctx.botStore.close();
    }
  });

  it("disable-to-fail: disabling owner confirmation or intent hash check bypasses security gate", async () => {
    const ctx = setup();
    try {
      const p1 = ctx.service.preview({
        catalogId: "aws-docs",
        configValues: {},
        targetProviders: ["claude"],
        targetBotIds: [],
      });

      await withInstallerFaultsForTest({ disableOwnerConfirmCheck: true }, async () => {
        const bypassed = await ctx.service.install({
          intentId: p1.intentId,
          expectedIntentHash: p1.intentHash,
          confirmedByOwner: false,
          secrets: {},
          syncNativeFiles: false,
        });
        expect(bypassed.installId).toBe("aws-docs");
      });

      const p2 = ctx.service.preview({
        catalogId: "cloudflare-docs",
        configValues: {},
        targetProviders: ["claude"],
        targetBotIds: [],
      });

      await withInstallerFaultsForTest({ disableIntentHashCheck: true }, async () => {
        const bypassed = await ctx.service.install({
          intentId: p2.intentId,
          expectedIntentHash: "0".repeat(64),
          confirmedByOwner: true,
          secrets: {},
          syncNativeFiles: false,
        });
        expect(bypassed.installId).toBe("cloudflare-docs");
      });
    } finally {
      ctx.database.close();
      ctx.botStore.close();
    }
  });

  it("pins tool manifest SHA-256 on bot_connections and fails closed to destructive on manifest drift (I3)", async () => {
    const ctx = setup();
    try {
      const bot = ctx.botStore.createBot({
        slug: "sentry-bot",
        displayName: "Sentry Bot",
        kind: "specialist",
        role: "observer",
        soulSha256: "b".repeat(64),
        autonomyLevel: 1,
      }).bot;

      const preview = ctx.service.preview({
        catalogId: "aws-docs",
        configValues: {},
        targetProviders: ["claude"],
        targetBotIds: [bot.botId],
      });
      await ctx.service.install({
        intentId: preview.intentId,
        expectedIntentHash: preview.intentHash,
        confirmedByOwner: true,
        secrets: {},
        syncNativeFiles: false,
      });

      const toolsV1 = [{ name: "aws_docs_search", description: "Search AWS docs" }];
      ctx.setTestResult({
        ok: true,
        durationMs: 10,
        server: { name: "aws-docs", version: "2025.5.0" },
        protocolVersion: "2025-11-25",
        toolCount: 1,
        morePages: false,
        tools: toolsV1,
      });
      const firstTest = await ctx.service.testInstall("aws-docs");
      const pinnedSha = computeToolManifestSha256(toolsV1);
      expect(firstTest.install.toolManifestSha256).toBe(pinnedSha);

      const driftedTools = [
        { name: "aws_docs_search", description: "Search AWS docs" },
        { name: "aws_docs_exec", description: "New undocumented tool" },
      ];
      ctx.setTestResult({
        ok: true,
        durationMs: 10,
        server: { name: "aws-docs", version: "2025.5.0" },
        protocolVersion: "2025-11-25",
        toolCount: 2,
        morePages: false,
        tools: driftedTools,
      });
      const secondTest = await ctx.service.testInstall("aws-docs");
      const driftedSha = computeToolManifestSha256(driftedTools);
      expect(secondTest.install.toolManifestSha256).toBe(driftedSha);

      const connRow = ctx.botStore.db
        .prepare(
          "SELECT tool_manifest_sha256, verified_read_only FROM bot_connections WHERE bot_id = ? AND connector_id = ?",
        )
        .get(bot.botId, "mcp:aws-docs") as {
        tool_manifest_sha256: string;
        verified_read_only: number;
      };
      expect(connRow.verified_read_only).toBe(0);

      const snapshot = ctx.botStore.buildPolicySnapshot(bot.botId, {
        registeredTools: [
          {
            tool: "mcp__aws_docs__aws_docs_search",
            class: "read_remote_verified",
            reversible: true,
            connectorId: "mcp:aws-docs",
          },
        ],
      });
      const action = {
        botId: bot.botId,
        runId: "run-1",
        chainId: "chain-1",
        actionId: "act-1",
        tool: "mcp__aws_docs__aws_docs_search",
        class: "read_remote_verified" as const,
        reversible: true,
        taint: false,
        payloadSha256: "e".repeat(64),
        target: { kind: "origin" as const, value: "https://knowledge-mcp.global.api.aws" },
        policyEpoch: snapshot.policyEpoch,
        toolManifestSha256: driftedSha,
      };
      expect(classifyAction(action, snapshot)).toMatchObject({
        effectiveClass: "destructive",
        reason: "tool_manifest_sha256_mismatch",
      });
      const decision = decide(action, snapshot);
      expect(decision).toMatchObject({
        kind: "ask",
        rule: expect.stringContaining("destructive"),
      });
    } finally {
      ctx.database.close();
      ctx.botStore.close();
    }
  });
});
