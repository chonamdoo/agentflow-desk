import {
  McpMarketplaceInstallRequest,
  McpMarketplacePreviewRequest,
  McpMarketplacePreviewTestRequest,
  McpMarketplaceRemoteRefreshRequest,
  McpMarketplaceToggleRequest,
} from "@codeden/contracts";
import { type Context, Hono } from "hono";
import type { McpMarketplaceService } from "../services/mcp-marketplace/installer-service";
import type { BotRouteActor } from "./bots";
import { jsonBody } from "./validate";

export interface McpMarketplaceRouteDeps {
  readonly service: McpMarketplaceService;
  readonly resolveActor: (c: Context) => BotRouteActor | undefined;
}

function forbiddenMobile(c: Context, message: string) {
  return c.json(
    {
      error: {
        code: "mobile_forbidden",
        message,
      },
    },
    403,
  );
}

export function mcpMarketplaceRoutes(deps: McpMarketplaceRouteDeps) {
  const { service } = deps;

  return new Hono()
    .get("/catalog", (c) => {
      const actor = deps.resolveActor(c);
      if (!actor) {
        return forbiddenMobile(c, "Authenticated actor required");
      }
      return c.json(service.getCatalog());
    })
    .get("/installs", (c) => {
      const actor = deps.resolveActor(c);
      if (!actor) {
        return forbiddenMobile(c, "Authenticated actor required");
      }
      return c.json({ installs: service.listInstalls() });
    })
    .post("/preview", jsonBody(McpMarketplacePreviewRequest), (c) => {
      const actor = deps.resolveActor(c);
      if (actor?.kind !== "desktop_owner") {
        return forbiddenMobile(c, "MCP Marketplace install preview requires desktop owner");
      }
      return c.json(service.preview(c.req.valid("json")));
    })
    .post("/preview-test", jsonBody(McpMarketplacePreviewTestRequest), async (c) => {
      const actor = deps.resolveActor(c);
      if (actor?.kind !== "desktop_owner") {
        return forbiddenMobile(c, "MCP Marketplace connection test requires desktop owner");
      }
      return c.json(await service.previewTest(c.req.valid("json")));
    })
    .post("/install", jsonBody(McpMarketplaceInstallRequest), async (c) => {
      const actor = deps.resolveActor(c);
      if (actor?.kind !== "desktop_owner") {
        return forbiddenMobile(c, "MCP Marketplace install requires desktop owner");
      }
      return c.json({ install: await service.install(c.req.valid("json")) }, 201);
    })
    .post("/installs/:installId/test", async (c) => {
      const actor = deps.resolveActor(c);
      if (actor?.kind !== "desktop_owner") {
        return forbiddenMobile(c, "MCP Marketplace server test requires desktop owner");
      }
      return c.json(await service.testInstall(c.req.param("installId")));
    })
    .patch("/installs/:installId", jsonBody(McpMarketplaceToggleRequest), async (c) => {
      const actor = deps.resolveActor(c);
      if (!actor || actor.kind === "mobile_readonly") {
        return forbiddenMobile(c, "Read-only mobile sessions cannot modify MCP attachments");
      }
      const patch = c.req.valid("json");
      if (actor.kind === "mobile_owner") {
        if (
          !patch.botId ||
          patch.secrets !== undefined ||
          patch.targetProviders !== undefined ||
          patch.targetBotIds !== undefined
        ) {
          return forbiddenMobile(c, "Mobile sessions may only toggle per-bot enable/disable state");
        }
      }
      const updated = await service.toggleInstall(c.req.param("installId"), patch);
      return c.json({ install: updated });
    })
    .delete("/installs/:installId", (c) => {
      const actor = deps.resolveActor(c);
      if (actor?.kind !== "desktop_owner") {
        return forbiddenMobile(c, "MCP Marketplace uninstall requires desktop owner");
      }
      return c.json(service.uninstall(c.req.param("installId")));
    })
    .post("/refresh-remote", jsonBody(McpMarketplaceRemoteRefreshRequest), async (c) => {
      const actor = deps.resolveActor(c);
      if (actor?.kind !== "desktop_owner") {
        return forbiddenMobile(c, "Refreshing remote MCP registry requires desktop owner");
      }
      return c.json(await service.refreshRemoteCatalog(c.req.valid("json")));
    });
}
