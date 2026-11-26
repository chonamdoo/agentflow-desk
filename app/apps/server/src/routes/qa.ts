import { ApproveQaRequestBody, CreateQaRequestBody, QaPlatform } from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { z } from "zod";
import { getRequestMobileSession } from "../network/ingress";
import type { QaActor, QaArtifactStore, QaService } from "../qa";
import { isRemoteRequest } from "../security";
import { badRequest } from "../services/errors";
import { errorResponse } from "./validate";

export interface QaRoutesDeps {
  readonly service: QaService;
  readonly artifactStore: QaArtifactStore;
  readonly resolveActor?: (c: Context) => QaActor | "denied_scope" | undefined;
  readonly log?: (message: string) => void;
}

const SAFE_ROUTE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;

function defaultResolveQaActor(c: Context): QaActor | "denied_scope" | undefined {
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

function parsePlatformParam(raw: string): QaPlatform {
  const parsed = QaPlatform.safeParse(raw);
  if (!parsed.success) {
    throw badRequest(`Invalid QA platform: ${raw}`);
  }
  return parsed.data;
}

function parseAttemptParam(raw: string): number {
  if (!/^[1-9][0-9]*$/.test(raw)) {
    throw badRequest(`Invalid attempt number: ${raw}`);
  }
  const value = Number(raw);
  if (!Number.isSafeInteger(value) || value < 1) {
    throw badRequest(`Invalid attempt number: ${raw}`);
  }
  return value;
}

function contentTypeForArtifact(artifactId: string, kind: string): string {
  const lower = artifactId.toLowerCase();
  if (lower.endsWith(".json") || kind === "summary_json") return "application/json; charset=utf-8";
  if (lower.endsWith(".html") || lower.endsWith(".htm") || kind === "report") {
    return "text/html; charset=utf-8";
  }
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".jpg") || lower.endsWith(".jpeg")) return "image/jpeg";
  if (lower.endsWith(".webp")) return "image/webp";
  if (lower.endsWith(".txt") || lower.endsWith(".log") || lower.endsWith(".xml")) {
    return "text/plain; charset=utf-8";
  }
  return "application/octet-stream";
}

export function createQaRoutes(deps: QaRoutesDeps) {
  const resolveActor = deps.resolveActor ?? defaultResolveQaActor;

  const requireReadActor = (c: Context): QaActor | Response => {
    const actor = resolveActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    if (actor === "denied_scope" || actor.kind === "qa_node") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Session scope is not allowed on /api/qa",
          },
        },
        403,
      );
    }
    return actor;
  };

  const requireOwnerActor = (c: Context): QaActor | Response => {
    const actor = requireReadActor(c);
    if (actor instanceof Response) return actor;
    if (actor.kind === "mobile_readonly") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Read-only mobile session cannot mutate QA requests or jobs",
          },
        },
        403,
      );
    }
    return actor;
  };

  return new Hono()
    .onError((error, c) => errorResponse(error, c, deps.log))
    .get("/requests", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const projectId = c.req.query("projectId")?.trim() || undefined;
      const afRun = c.req.query("afRun")?.trim() || undefined;
      if (projectId !== undefined && !SAFE_ROUTE_ID_RE.test(projectId)) {
        throw badRequest("Invalid projectId");
      }
      if (afRun !== undefined && !SAFE_ROUTE_ID_RE.test(afRun)) {
        throw badRequest("Invalid afRun");
      }
      return c.json(deps.service.listRequests({ projectId, afRun }));
    })
    .post("/requests", async (c) => {
      const actor = requireOwnerActor(c);
      if (actor instanceof Response) return actor;
      const raw: unknown = await c.req.json().catch(() => undefined);
      if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
        throw badRequest("Expected a JSON object");
      }
      const parsed = CreateQaRequestBody.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(deps.service.createRequest(parsed.data, actor), 200);
    })
    .get("/requests/:requestId", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) {
        throw badRequest("Invalid requestId");
      }
      return c.json(deps.service.getRequest(requestId));
    })
    .post("/requests/:requestId/approve", async (c) => {
      const actor = requireOwnerActor(c);
      if (actor instanceof Response) return actor;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) {
        throw badRequest("Invalid requestId");
      }
      const raw: unknown = await c.req.json().catch(() => undefined);
      if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
        throw badRequest("Expected a JSON object");
      }
      const parsed = ApproveQaRequestBody.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(
        deps.service.approveRequest(requestId, parsed.data.expectedPayloadSha256, actor),
      );
    })
    .post("/requests/:requestId/jobs/:platform/:attempt/cancel", (c) => {
      const actor = requireOwnerActor(c);
      if (actor instanceof Response) return actor;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) {
        throw badRequest("Invalid requestId");
      }
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      return c.json(deps.service.cancelAttempt(requestId, platform, attempt, actor));
    })
    .post("/requests/:requestId/jobs/:platform/rerun", (c) => {
      const actor = requireOwnerActor(c);
      if (actor instanceof Response) return actor;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) {
        throw badRequest("Invalid requestId");
      }
      const platform = parsePlatformParam(c.req.param("platform"));
      return c.json(deps.service.rerunPlatform(requestId, platform, actor));
    })
    .get("/requests/:requestId/jobs/:platform/:attempt/artifacts/:artifactId", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const requestId = c.req.param("requestId");
      const artifactId = c.req.param("artifactId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) {
        throw badRequest("Invalid requestId");
      }
      if (!SAFE_ROUTE_ID_RE.test(artifactId)) {
        throw badRequest("Invalid artifactId");
      }
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const { artifact, bytes } = deps.artifactStore.readArtifact(
        requestId,
        platform,
        attempt,
        artifactId,
      );
      return c.body(new Uint8Array(bytes), 200, {
        "Content-Type": contentTypeForArtifact(artifact.artifactId, artifact.kind),
        "Content-Length": String(bytes.byteLength),
        "Cache-Control": "private, no-store",
        "X-Content-Type-Options": "nosniff",
        "X-Content-SHA256": artifact.sha256,
      });
    });
}
