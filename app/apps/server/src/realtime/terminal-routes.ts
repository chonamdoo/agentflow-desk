import { TerminalQuery } from "@codeden/contracts";
import { upgradeWebSocket } from "@hono/node-server";
import type { Hono } from "hono";
import type { AfLegacyRouteGuard } from "../af/legacy-guard";
import type { AppServices } from "../services/container";
import { ServiceError } from "../services/errors";
import type { TerminalBridge } from "./terminals";

export function mountTerminalSocket(
  app: Hono,
  terminals: TerminalBridge,
  services: AppServices,
  afGuard: AfLegacyRouteGuard,
): void {
  app.get("/ws/pty", async (c, next) => {
    const query = TerminalQuery.safeParse(c.req.query());
    if (!query.success)
      return c.json({ error: { code: "bad_request", message: "Invalid terminal query" } }, 400);
    const explicitCwd = c.req.query("cwd");
    const session = query.data.sessionId
      ? services.sessionRepo.find(query.data.sessionId)?.session
      : undefined;
    const candidateCwds = [
      ...(explicitCwd ? [explicitCwd] : []),
      ...(session?.worktreePath ? [session.worktreePath] : []),
      session?.cwd ?? services.paths.home,
    ];
    try {
      for (const candidate of candidateCwds) afGuard.assertTerminalOpenAllowed(candidate);
    } catch (error) {
      if (error instanceof ServiceError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      throw error;
    }
    return upgradeWebSocket(() => terminals.handlers(query.data))(c, next);
  });
}
