import {
  AfCompareDiagnosticsRequest,
  AfDiagnosticsToggle,
  AfRecordUiRenderRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import type { AfDiagnosticsTracker } from "../af/diagnostics";
import type { ProjectionDb } from "../af/projection-db";
import type { AfInvokeFn } from "../af/routes-table";
import { badRequest } from "../services/errors";
import { errorResponse } from "./validate";

export interface AfDiagnosticsRouteDeps {
  diagnostics: AfDiagnosticsTracker;
  af: AfInvokeFn;
  homeDir: string;
  getProjectionDb: () => ProjectionDb | null | undefined;
  log?: (message: string) => void;
}

export function afDiagnosticsRoutes(deps: AfDiagnosticsRouteDeps) {
  return new Hono()
    .onError((error, c) => errorResponse(error, c, deps.log))
    .get("/", (c) => c.json(deps.diagnostics.getState()))
    .post("/compare", async (c) => {
      const raw: unknown = await c.req.json().catch(() => undefined);
      const parsed = AfCompareDiagnosticsRequest.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(parsed.error.message);
      }
      const pdb = deps.getProjectionDb();
      const proj = pdb?.isInitialized()
        ? pdb.getProjects().find((entry) => entry.id === parsed.data.projectId)
        : undefined;
      const cwd = proj?.path ?? deps.homeDir;
      const report = await deps.diagnostics.compareWithFreshBoard(
        parsed.data,
        deps.af,
        cwd,
        Boolean(proj),
      );
      return c.json(report);
    })
    .post("/render", async (c) => {
      const raw: unknown = await c.req.json().catch(() => undefined);
      const parsed = AfRecordUiRenderRequest.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(parsed.error.message);
      }
      const trace = deps.diagnostics.recordUiRender(parsed.data);
      return c.json({ ok: true as const, trace });
    })
    .post("/toggle", async (c) => {
      const raw: unknown = await c.req.json().catch(() => undefined);
      const parsed = AfDiagnosticsToggle.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(parsed.error.message);
      }
      deps.diagnostics.setEnabled(parsed.data.enabled);
      return c.json({ enabled: deps.diagnostics.isEnabled() });
    });
}
