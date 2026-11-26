import {
  Id,
  QA_NODE_SCOPE,
  QaNodeClaimRequest,
  QaNodeLeaseRequest,
  QaNodeReportRequest,
  QaPlatform,
} from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { z } from "zod";
import { getRequestMobileSession } from "../network/ingress";
import { type QaNodeLeaseManager, QaNodeUnauthorizedError } from "../qa";
import { badRequest } from "../services/errors";
import { errorResponse } from "./validate";

export interface QaNodeRoutesDeps {
  readonly leaseManager: QaNodeLeaseManager;
  readonly log?: (message: string) => void;
}

const SAFE_ROUTE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;

const QaNodeOptionalTargetLeaseRequest = QaNodeLeaseRequest.extend({
  requestId: Id.optional(),
  platform: QaPlatform.optional(),
  attempt: z.int().positive().optional(),
});

const QaNodeOptionalTargetReportRequest = QaNodeReportRequest.extend({
  requestId: Id.optional(),
  platform: QaPlatform.optional(),
  attempt: z.int().positive().optional(),
});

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

function requireQaNodeSessionId(c: Context): string | Response {
  const session = getRequestMobileSession(c.req.raw);
  if (!session) {
    return c.json(
      { error: { code: "sign_in_required", message: "QA node session authentication required" } },
      401,
    );
  }
  if (session.scope !== QA_NODE_SCOPE) {
    return c.json(
      {
        error: {
          code: "mobile_scope_denied",
          message: "Only qa:node sessions can access /api/qa-node/*",
        },
      },
      403,
    );
  }
  return session.id;
}

async function readJsonObject(c: Context): Promise<Record<string, unknown>> {
  const raw: unknown = await c.req.json().catch(() => undefined);
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw badRequest("Expected a JSON object");
  }
  return raw as Record<string, unknown>;
}

export function createQaNodeRoutes(deps: QaNodeRoutesDeps) {
  const { leaseManager } = deps;

  return new Hono()
    .onError((error, c) => {
      if (error instanceof QaNodeUnauthorizedError) {
        return c.json({ error: { code: error.code, message: error.message } }, 401);
      }
      return errorResponse(error, c, deps.log);
    })
    .post("/claim", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const raw = await c.req.json().catch(() => ({}));
      const parsed = QaNodeClaimRequest.safeParse(raw);
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(leaseManager.claimJob(sessionId, parsed.data), 200);
    })
    .post("/heartbeat", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const parsed = QaNodeOptionalTargetLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(leaseManager.heartbeat(sessionId, parsed.data), 200);
    })
    .post("/jobs/:requestId/:platform/:attempt/heartbeat", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) throw badRequest("Invalid requestId");
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const parsed = QaNodeLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(
        leaseManager.heartbeat(sessionId, {
          leaseId: parsed.data.leaseId,
          requestId,
          platform,
          attempt,
        }),
        200,
      );
    })
    .post("/started", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const parsed = QaNodeOptionalTargetLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(leaseManager.ackStarted(sessionId, parsed.data), 200);
    })
    .post("/jobs/:requestId/:platform/:attempt/started", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) throw badRequest("Invalid requestId");
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const parsed = QaNodeLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(
        leaseManager.ackStarted(sessionId, {
          leaseId: parsed.data.leaseId,
          requestId,
          platform,
          attempt,
        }),
        200,
      );
    })
    .post("/report", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const parsed = QaNodeOptionalTargetReportRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(leaseManager.reportResult(sessionId, parsed.data), 200);
    })
    .post("/jobs/:requestId/:platform/:attempt/report", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) throw badRequest("Invalid requestId");
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const parsed = QaNodeReportRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(
        leaseManager.reportResult(sessionId, {
          ...parsed.data,
          requestId,
          platform,
          attempt,
        }),
        200,
      );
    })
    .post("/cancel-ack", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const parsed = QaNodeOptionalTargetLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(leaseManager.confirmCancel(sessionId, parsed.data), 200);
    })
    .post("/jobs/:requestId/:platform/:attempt/cancel-ack", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) throw badRequest("Invalid requestId");
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const parsed = QaNodeLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(
        leaseManager.confirmCancel(sessionId, {
          leaseId: parsed.data.leaseId,
          requestId,
          platform,
          attempt,
        }),
        200,
      );
    })
    .post("/release", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const parsed = QaNodeOptionalTargetLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(leaseManager.releaseUnstarted(sessionId, parsed.data), 200);
    })
    .post("/jobs/:requestId/:platform/:attempt/release", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const requestId = c.req.param("requestId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) throw badRequest("Invalid requestId");
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const parsed = QaNodeLeaseRequest.safeParse(await readJsonObject(c));
      if (!parsed.success) {
        throw badRequest(z.prettifyError(parsed.error));
      }
      return c.json(
        leaseManager.releaseUnstarted(sessionId, {
          leaseId: parsed.data.leaseId,
          requestId,
          platform,
          attempt,
        }),
        200,
      );
    })
    .put("/jobs/:requestId/:platform/:attempt/artifacts/:artifactId", async (c) => {
      const sessionId = requireQaNodeSessionId(c);
      if (sessionId instanceof Response) return sessionId;
      const requestId = c.req.param("requestId");
      const artifactId = c.req.param("artifactId");
      if (!SAFE_ROUTE_ID_RE.test(requestId)) throw badRequest("Invalid requestId");
      if (!SAFE_ROUTE_ID_RE.test(artifactId)) throw badRequest("Invalid artifactId");
      const platform = parsePlatformParam(c.req.param("platform"));
      const attempt = parseAttemptParam(c.req.param("attempt"));
      const leaseId = (c.req.header("x-qa-lease-id") ?? c.req.query("leaseId") ?? "").trim();
      if (!leaseId) {
        throw badRequest("Missing leaseId (x-qa-lease-id header or leaseId query param)");
      }
      const kind = (
        c.req.header("x-qa-artifact-kind") ??
        c.req.header("x-qa-kind") ??
        c.req.query("kind") ??
        "artifact"
      ).trim();
      const expectedSha256 =
        (c.req.header("x-content-sha256") ?? c.req.query("sha256") ?? "").trim() || undefined;
      const rawBytesHeader = (c.req.header("x-content-bytes") ?? c.req.query("bytes") ?? "").trim();
      let expectedBytes: number | undefined;
      if (rawBytesHeader) {
        if (!/^[0-9]+$/.test(rawBytesHeader)) {
          throw badRequest("Invalid expected bytes header");
        }
        expectedBytes = Number(rawBytesHeader);
      }
      const bytes = new Uint8Array(await c.req.arrayBuffer());
      const result = leaseManager.uploadArtifact(sessionId, {
        requestId,
        platform,
        attempt,
        artifactId,
        kind,
        leaseId,
        bytes,
        expectedSha256,
        expectedBytes,
      });
      return c.json(result, 200);
    });
}
