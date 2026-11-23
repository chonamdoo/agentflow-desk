import { timingSafeEqual } from "node:crypto";
import type { AddressInfo } from "node:net";
import { serve, upgradeWebSocket } from "@hono/node-server";
import { Hono } from "hono";
import { WebSocketServer } from "ws";
import type { connectionHandlers } from "./connection";
import { handleMcpRequest, type McpUpstream } from "./mcp/proxy";

const LOOPBACK = /^(127\.0\.0\.1|localhost|\[::1\])(:\d+)?$/i;

export class RunnerListener {
  private readonly sockets = new WebSocketServer({ noServer: true });
  private app: Hono | undefined;
  private server: ReturnType<typeof serve> | undefined;

  async listen(port: number): Promise<number> {
    this.server = await new Promise<ReturnType<typeof serve>>((resolve, reject) => {
      const server = serve(
        {
          fetch: (request: Request, ...rest: unknown[]) =>
            (
              this.app as unknown as {
                fetch: (r: Request, ...args: unknown[]) => Response | Promise<Response>;
              }
            ).fetch(request, ...rest),
          port,
          hostname: "127.0.0.1",
          websocket: { server: this.sockets },
        },
        () => resolve(server),
      );
      server.once("error", reject);
    });
    return (this.server.address() as AddressInfo).port;
  }

  configure(opts: {
    token: string;
    health: () => { ok: boolean; shuttingDown?: true; version: string; runnerId: string };
    isShuttingDown: () => boolean;
    isSuperseded?: () => boolean;
    mcpUpstream: () => McpUpstream | undefined;
    connect: () => ReturnType<typeof connectionHandlers>;
  }): void {
    const app = new Hono();
    app.use("*", async (c, next) => {
      if (opts.isSuperseded?.()) return c.text("Replaced by another runner", 503);
      if (!LOOPBACK.test(c.req.header("host") ?? "")) return c.text("Forbidden host", 403);
      // Only the server and agents' MCP clients call the runner; a browser page never may.
      if (c.req.header("origin") !== undefined) return c.text("Forbidden origin", 403);
      return next();
    });
    // Agents authenticate with their session-scoped token, validated by the server.
    app.all("/mcp", (c) => handleMcpRequest(c.req.raw, opts.mcpUpstream()));
    app.use("*", async (c, next) => {
      const auth = c.req.header("authorization") ?? "";
      const given = Buffer.from(auth.replace(/^Bearer\s+/i, ""));
      const expected = Buffer.from(opts.token);
      if (given.length !== expected.length || !timingSafeEqual(given, expected)) {
        return c.text("Unauthorized", 401);
      }
      return next();
    });
    app.get("/health", (c) => c.json(opts.health()));
    app.use("/runner", async (c, next) => {
      if (opts.isShuttingDown()) return c.text("Runner is shutting down", 503);
      return next();
    });
    app.get("/runner", upgradeWebSocket(opts.connect));
    this.app = app;
  }

  closeSockets(): void {
    this.sockets.close();
  }

  async closeServer(): Promise<void> {
    const server = this.server;
    if (!server) return;
    await new Promise<void>((resolve) => {
      server.close(() => resolve());
      if ("closeAllConnections" in server) server.closeAllConnections();
    });
  }
}
