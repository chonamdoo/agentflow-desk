import {
  HarnessProgressListQuery,
  QaEvidenceListQuery,
  QaEvidenceSubmitRequest,
} from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { z } from "zod";
import type { ProjectionDb } from "../af/projection-db";
import { HarnessProgressProjector } from "../harness-progress";
import { getRequestMobileSession } from "../network/ingress";
import { QaEvidenceCollector } from "../qa-evidence";
import { isRemoteRequest } from "../security";
import { badRequest, notFound } from "../services/errors";
import { errorResponse } from "./validate";

export interface HarnessProgressRouteActor {
  readonly kind: "desktop_owner" | "mobile_owner" | "mobile_readonly";
  readonly id: string;
}

export interface HarnessProgressRoutesDeps {
  readonly projector?: HarnessProgressProjector;
  readonly qaEvidence?: QaEvidenceCollector;
  readonly getProjectionDb?: () => ProjectionDb | null | undefined;
  readonly resolveActor?: (c: Context) => HarnessProgressRouteActor | undefined;
  readonly log?: (message: string) => void;
}

const SAFE_ROUTE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;

function defaultResolveActor(c: Context): HarnessProgressRouteActor | "denied_scope" | undefined {
  const mobile = getRequestMobileSession(c.req.raw);
  if (mobile) {
    if (mobile.scope === "mobile:standard") {
      return { kind: "mobile_owner", id: mobile.id ?? "mobile-human" };
    }
    if (mobile.scope === "mobile:readonly") {
      return { kind: "mobile_readonly", id: mobile.id ?? "mobile-readonly" };
    }
    if (mobile.scope === "desktop:attach") {
      return { kind: "desktop_owner", id: mobile.id ?? "desktop-attach" };
    }
    return "denied_scope";
  }
  if (isRemoteRequest(c)) return undefined;
  return { kind: "desktop_owner", id: "local-human" };
}

function parseQueryRecord<S extends z.ZodType>(
  schema: S,
  rawQuery: Record<string, string>,
): z.output<S> {
  const cleaned: Record<string, string> = {};
  for (const [key, value] of Object.entries(rawQuery)) {
    if (value !== "") cleaned[key] = value;
  }
  const parsed = schema.safeParse(cleaned);
  if (!parsed.success) {
    throw badRequest(z.prettifyError(parsed.error));
  }
  return parsed.data;
}

export function createHarnessProgressRoutes(deps: HarnessProgressRoutesDeps = {}) {
  const projector = deps.projector ?? new HarnessProgressProjector();
  const qaEvidence = deps.qaEvidence ?? new QaEvidenceCollector();
  const resolveActor = deps.resolveActor ?? defaultResolveActor;

  const requireReadActor = (c: Context): HarnessProgressRouteActor | Response => {
    const actor = resolveActor(c);
    if (actor === "denied_scope" || (!actor && getRequestMobileSession(c.req.raw) !== undefined)) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Session scope is not allowed on QA evidence routes",
          },
        },
        403,
      );
    }
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    return actor;
  };

  const requireMutatingActor = (c: Context): HarnessProgressRouteActor | Response => {
    const actor = requireReadActor(c);
    if (actor instanceof Response) return actor;
    if (actor.kind !== "desktop_owner" && actor.kind !== "mobile_owner") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Read-only mobile session cannot submit QA evidence",
          },
        },
        403,
      );
    }
    return actor;
  };

  return new Hono()
    .onError((error, c) => errorResponse(error, c, deps.log))
    .get("/harness-progress", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const query = parseQueryRecord(HarnessProgressListQuery, c.req.query());
      projector.syncFromProjectionDb(deps.getProjectionDb?.());
      return c.json(projector.getListResponse(query));
    })
    .get("/harness-progress/:runId", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const runId = c.req.param("runId");
      if (!SAFE_ROUTE_ID_RE.test(runId)) {
        throw badRequest("Invalid runId");
      }
      projector.syncFromProjectionDb(deps.getProjectionDb?.());
      const snapshot = projector.getRun(runId);
      if (!snapshot) {
        throw notFound(`Harness progress not found for run ${runId}`);
      }
      return c.json(snapshot);
    })
    .get("/qa-evidence", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const query = parseQueryRecord(QaEvidenceListQuery, c.req.query());
      return c.json(qaEvidence.list(query));
    })
    .get("/qa-evidence/:evidenceId", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const evidenceId = c.req.param("evidenceId");
      if (!SAFE_ROUTE_ID_RE.test(evidenceId)) {
        throw badRequest("Invalid evidenceId");
      }
      const record = qaEvidence.getById(evidenceId);
      if (!record) {
        throw notFound(`QA evidence not found: ${evidenceId}`);
      }
      return c.json(record);
    })
    .get("/qa-evidence/:evidenceId/image", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const evidenceId = c.req.param("evidenceId");
      if (!SAFE_ROUTE_ID_RE.test(evidenceId)) {
        throw badRequest("Invalid evidenceId");
      }
      const artifactId = c.req.query("artifactId");
      if (artifactId !== undefined && !SAFE_ROUTE_ID_RE.test(artifactId)) {
        throw badRequest("Invalid artifactId");
      }
      const image = qaEvidence.readImage(evidenceId, artifactId);
      if (!image.ok) {
        return c.json({ error: { code: image.code, message: image.message } }, image.status);
      }
      return c.body(new Uint8Array(image.bytes), 200, {
        "Content-Type": image.artifact.mimeType,
        "Content-Length": String(image.bytes.length),
        "Cache-Control": "private, no-store",
        "X-Content-Type-Options": "nosniff",
        "X-Content-SHA256": image.artifact.sha256,
        "Content-Disposition": "inline",
      });
    })
    .post("/qa-evidence", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      const raw: unknown = await c.req.json().catch(() => undefined);
      if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
        throw badRequest("Expected a JSON object");
      }
      const parsed = QaEvidenceSubmitRequest.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      const record = qaEvidence.submit(parsed.data, `${actor.kind}:${actor.id}`);
      return c.json(record, 201);
    });
}
