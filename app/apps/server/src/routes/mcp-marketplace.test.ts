import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { HostMode, McpServerTestResult } from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../bots/core/bot-store";
import { openDatabase } from "../db/client";
import { McpMarketplaceService } from "../services/mcp-marketplace/installer-service";
import { McpVaultStore } from "../services/mcp-marketplace/vault-store";
import { SettingsStore } from "../settings-store";
import type { BotRouteActor } from "./bots";
import { mcpMarketplaceRoutes } from "./mcp-marketplace";
import { errorResponse } from "./validate";

describe("MCP marketplace HTTP routes", () => {
  const dirs: string[] = [];

  function setup(initialActor: BotRouteActor | undefined = { kind: "desktop_owner", id: "owner" }) {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-mcp-routes-"));
    dirs.push(dir);
    const database = openDatabase(":memory:");
    const botStore = new BotStore(":memory:");
    const settings = new SettingsStore(join(dir, "settings.json"));
    const vault = new McpVaultStore({ homeDir: dir, hostId: "host-route-test" });
    let actor: BotRouteActor | undefined = initialActor;
    let hostMode: HostMode = "normal";

    const testResult: McpServerTestResult = {
      ok: true,
      durationMs: 15,
      server: { name: "aws-docs", version: "2025.5.0" },
      protocolVersion: "2025-11-25",
      toolCount: 1,
      morePages: false,
      tools: [{ name: "aws_docs_search", description: "Search docs" }],
    };

    const service = new McpMarketplaceService({
      db: database.db,
      botDb: botStore.db,
      vault,
      runner: { request: async () => testResult as never },
      settings,
      getHostMode: () => hostMode,
      ssrfOptions: {
        resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      },
    });

    const app = new Hono()
      .onError((err, c) => errorResponse(err, c))
      .route(
        "/api/mcp-marketplace",
        mcpMarketplaceRoutes({
          service,
          resolveActor: () => actor,
        }),
      );

    return {
      app,
      database,
      botStore,
      service,
      setActor: (next: BotRouteActor | undefined) => {
        actor = next;
      },
      setHostMode: (next: HostMode) => {
        hostMode = next;
      },
    };
  }

  afterEach(() => {
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  it("enforces boot-hold 409 on install/test/refresh while allowing catalog/installs/disable", async () => {
    const ctx = setup();
    try {
      const previewRes = await ctx.app.request("/api/mcp-marketplace/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          catalogId: "aws-docs",
          configValues: {},
          targetProviders: ["claude"],
          targetBotIds: [],
        }),
      });
      expect(previewRes.status).toBe(200);
      const previewBody = (await previewRes.json()) as {
        intentId: string;
        intentHash: string;
      };

      const installRes = await ctx.app.request("/api/mcp-marketplace/install", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          intentId: previewBody.intentId,
          expectedIntentHash: previewBody.intentHash,
          confirmedByOwner: true,
          secrets: {},
          syncNativeFiles: false,
        }),
      });
      expect(installRes.status).toBe(201);

      ctx.setHostMode("boot-hold");

      const catalogRes = await ctx.app.request("/api/mcp-marketplace/catalog");
      expect(catalogRes.status).toBe(200);

      const installsRes = await ctx.app.request("/api/mcp-marketplace/installs");
      expect(installsRes.status).toBe(200);

      const blockedTest = await ctx.app.request("/api/mcp-marketplace/installs/aws-docs/test", {
        method: "POST",
      });
      expect(blockedTest.status).toBe(409);
      expect(await blockedTest.json()).toMatchObject({ error: { code: "host_boot_hold" } });

      const blockedRefresh = await ctx.app.request("/api/mcp-marketplace/refresh-remote", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ url: "https://registry.example.com/catalog.json" }),
      });
      expect(blockedRefresh.status).toBe(409);

      const blockedEnable = await ctx.app.request("/api/mcp-marketplace/installs/aws-docs", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ enabled: true }),
      });
      expect(blockedEnable.status).toBe(409);

      const disableRes = await ctx.app.request("/api/mcp-marketplace/installs/aws-docs", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ enabled: false }),
      });
      expect(disableRes.status).toBe(200);
      expect(((await disableRes.json()) as { install: { enabled: boolean } }).install.enabled).toBe(
        false,
      );
    } finally {
      ctx.database.close();
      ctx.botStore.close();
    }
  });

  it("enforces mobile boundaries: mobile:standard per-bot toggle only, mobile:readonly read-only, install/secrets 403", async () => {
    const ctx = setup();
    try {
      const preview = ctx.service.preview({
        catalogId: "aws-docs",
        configValues: {},
        targetProviders: ["claude"],
        targetBotIds: [],
      });
      await ctx.service.install({
        intentId: preview.intentId,
        expectedIntentHash: preview.intentHash,
        confirmedByOwner: true,
        secrets: {},
        syncNativeFiles: false,
      });

      ctx.setActor({ kind: "mobile_owner", id: "phone-1" });
      expect((await ctx.app.request("/api/mcp-marketplace/catalog")).status).toBe(200);
      expect((await ctx.app.request("/api/mcp-marketplace/installs")).status).toBe(200);

      const mobilePreview = await ctx.app.request("/api/mcp-marketplace/preview", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ catalogId: "aws-docs", configValues: {} }),
      });
      expect(mobilePreview.status).toBe(403);
      expect(await mobilePreview.json()).toMatchObject({ error: { code: "mobile_forbidden" } });

      const mobileSecretPatch = await ctx.app.request("/api/mcp-marketplace/installs/aws-docs", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ botId: "bot-1", secrets: { KEY: "val" } }),
      });
      expect(mobileSecretPatch.status).toBe(403);

      const mobileBotToggle = await ctx.app.request("/api/mcp-marketplace/installs/aws-docs", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ botId: "bot-1", enabled: true }),
      });
      expect(mobileBotToggle.status).toBe(200);
      expect(
        ((await mobileBotToggle.json()) as { install: { targetBotIds: string[] } }).install
          .targetBotIds,
      ).toEqual(["bot-1"]);

      ctx.setActor({ kind: "mobile_readonly", id: "phone-ro" });
      expect((await ctx.app.request("/api/mcp-marketplace/installs")).status).toBe(200);
      const roToggle = await ctx.app.request("/api/mcp-marketplace/installs/aws-docs", {
        method: "PATCH",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ botId: "bot-1", enabled: false }),
      });
      expect(roToggle.status).toBe(403);
    } finally {
      ctx.database.close();
      ctx.botStore.close();
    }
  });
});
