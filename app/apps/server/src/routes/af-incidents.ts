import {
  AfIncidentApproveRequest,
  AfIncidentEvaluateReopenRequest,
  AfIncidentForwardDiagnosticRequest,
  AfIncidentLinkRequest,
  AfIncidentMergeRequest,
  AfIncidentPublishConfigRequest,
  AfIncidentPublishRequest,
  AfIncidentReassignRequest,
  AfIncidentReportRequest,
  AfIncidentSplitRequest,
  AfIncidentTrackingUpdateRequest,
  SafeIncidentId,
} from "@codeden/contracts";
import { Hono } from "hono";
import type { z } from "zod";
import type { AfDiagnosticsTracker } from "../af/diagnostics";
import type { IncidentTrackingStore } from "../af/incident-tracking-store";
import { AfIncidentService } from "../af/incidents";
import type { AfInvokeFn } from "../af/routes-table";
import { badRequest } from "../services/errors";
import { errorResponse } from "./validate";

export interface AfIncidentsRouteDeps {
  af: AfInvokeFn;
  homeDir: string;
  diagnostics?: AfDiagnosticsTracker;
  trackingStore?: IncidentTrackingStore;
  log?: (message: string) => void;
}

async function parseBody<T>(req: Request, schema: z.ZodType<T>): Promise<T> {
  const raw: unknown = await req.json().catch(() => undefined);
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw badRequest(parsed.error.message);
  }
  return parsed.data;
}

export function afIncidentsRoutes(deps: AfIncidentsRouteDeps) {
  const service = new AfIncidentService({
    af: deps.af,
    homeDir: deps.homeDir,
    diagnostics: deps.diagnostics,
    trackingStore: deps.trackingStore,
  });

  return new Hono()
    .onError((error, c) => errorResponse(error, c, deps.log))
    .get("/", async (c) => c.json(await service.getOverview()))
    .get("/drafts/:draftId", async (c) => {
      const parsedId = SafeIncidentId.safeParse(c.req.param("draftId"));
      if (!parsedId.success) {
        throw badRequest(parsedId.error.message);
      }
      return c.json(await service.showDraft(parsedId.data));
    })
    .post("/report", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentReportRequest);
      return c.json(await service.report(body));
    })
    .post("/forward-diagnostic", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentForwardDiagnosticRequest);
      return c.json(await service.forwardDiagnosticDraft(body));
    })
    .post("/reassign", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentReassignRequest);
      return c.json(await service.reassign(body));
    })
    .post("/merge", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentMergeRequest);
      return c.json(await service.merge(body));
    })
    .post("/split", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentSplitRequest);
      return c.json(await service.split(body));
    })
    .post("/link", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentLinkRequest);
      return c.json(await service.link(body));
    })
    .post("/publish-config", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentPublishConfigRequest);
      return c.json(await service.configurePublish(body));
    })
    .post("/approve", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentApproveRequest);
      return c.json(await service.approve(body));
    })
    .post("/publish", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentPublishRequest);
      return c.json(await service.publish(body));
    })
    .post("/evaluate-reopen", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentEvaluateReopenRequest);
      return c.json(await service.evaluateReopen(body));
    })
    .post("/tracking", async (c) => {
      const body = await parseBody(c.req.raw, AfIncidentTrackingUpdateRequest);
      return c.json(await service.updateTracking(body));
    });
}
