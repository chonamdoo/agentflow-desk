import type { MiddlewareHandler } from "hono";
import { bodyLimit } from "hono/body-limit";
import { QA_ARTIFACT_DEFAULT_LIMITS } from "../qa/artifact-store";
import { MAX_AUDIO_BYTES } from "../services/voice/voice-service";

export const DEFAULT_API_BODY_LIMIT_BYTES = 1024 * 1024;
export const AUTOMATION_IMPORT_BODY_LIMIT_BYTES = 2 * 1024 * 1024;
export const FILE_WRITE_BODY_LIMIT_BYTES = 4 * 1024 * 1024;
export const QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES = QA_ARTIFACT_DEFAULT_LIMITS.maxFileBytes;
export const AUDIO_UPLOAD_BODY_LIMIT_BYTES = MAX_AUDIO_BYTES + 2 * 1024 * 1024;
export const ATTACHMENT_API_BODY_LIMIT_BYTES = 64 * 1024 * 1024;

const ATTACHMENT_ROUTE_PATTERNS: Array<{ method: string; pattern: RegExp }> = [
  { method: "POST", pattern: /^\/api\/sessions\/?$/ },
  { method: "POST", pattern: /^\/api\/sessions\/[^/]+\/messages\/?$/ },
  { method: "POST", pattern: /^\/api\/sessions\/[^/]+\/steer\/?$/ },
  { method: "PATCH", pattern: /^\/api\/sessions\/[^/]+\/queue\/[^/]+\/?$/ },
  { method: "POST", pattern: /^\/api\/orchestration\/orchestrator\/messages\/?$/ },
  { method: "POST", pattern: /^\/api\/orchestration\/projects\/[^/]+\/pm\/messages\/?$/ },
];

const AUTOMATION_IMPORT_PATTERNS: RegExp[] = [
  /^\/api\/automations\/import\/?$/,
  /^\/api\/automations\/import\/preview\/?$/,
];

const AUDIO_UPLOAD_PATTERN = /^\/api\/stt\/?$/;
const QA_ARTIFACT_UPLOAD_PATTERN =
  /^\/api\/qa-node\/jobs\/[^/]+\/[^/]+\/[^/]+\/artifacts\/[^/]+\/?$/;
const FILE_WRITE_ROUTE_PATTERNS: Array<{ method: string; pattern: RegExp }> = [
  { method: "PUT", pattern: /^\/api\/files\/?$/ },
  { method: "PUT", pattern: /^\/api\/agent-config\/file\/?$/ },
  { method: "POST", pattern: /^\/api\/agent-config\/file\/?$/ },
  { method: "POST", pattern: /^\/api\/agent-config\/diff\/?$/ },
];

function normalizeApiPath(pathname: string): string {
  if (pathname === "/api" || pathname.startsWith("/api/")) return pathname;
  return `/api${pathname.startsWith("/") ? pathname : `/${pathname}`}`;
}

export function resolveApiBodyLimit(method: string, pathname: string): number {
  const upper = method.toUpperCase();
  const normalized = normalizeApiPath(pathname);
  if (upper === "POST" && AUDIO_UPLOAD_PATTERN.test(normalized)) {
    return AUDIO_UPLOAD_BODY_LIMIT_BYTES;
  }
  if (upper === "PUT" && QA_ARTIFACT_UPLOAD_PATTERN.test(normalized)) {
    return QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES;
  }
  if (FILE_WRITE_ROUTE_PATTERNS.some((r) => r.method === upper && r.pattern.test(normalized))) {
    return FILE_WRITE_BODY_LIMIT_BYTES;
  }
  if (upper === "POST" && AUTOMATION_IMPORT_PATTERNS.some((re) => re.test(normalized))) {
    return AUTOMATION_IMPORT_BODY_LIMIT_BYTES;
  }
  if (ATTACHMENT_ROUTE_PATTERNS.some((r) => r.method === upper && r.pattern.test(normalized))) {
    return ATTACHMENT_API_BODY_LIMIT_BYTES;
  }
  return DEFAULT_API_BODY_LIMIT_BYTES;
}

function makeLimiter(maxSize: number): MiddlewareHandler {
  return bodyLimit({
    maxSize,
    onError: (c) =>
      c.json(
        {
          error: {
            code: "payload_too_large",
            message: `Request body exceeds maximum size of ${maxSize} bytes`,
          },
        },
        413,
      ),
  });
}

const defaultLimiter = makeLimiter(DEFAULT_API_BODY_LIMIT_BYTES);
const automationImportLimiter = makeLimiter(AUTOMATION_IMPORT_BODY_LIMIT_BYTES);
const fileWriteLimiter = makeLimiter(FILE_WRITE_BODY_LIMIT_BYTES);
const qaArtifactUploadLimiter = makeLimiter(QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES);
const audioUploadLimiter = makeLimiter(AUDIO_UPLOAD_BODY_LIMIT_BYTES);
const attachmentLimiter = makeLimiter(ATTACHMENT_API_BODY_LIMIT_BYTES);

export function apiBodyLimitMiddleware(): MiddlewareHandler {
  return async (c, next) => {
    const limit = resolveApiBodyLimit(c.req.method, new URL(c.req.url).pathname);
    if (limit === AUDIO_UPLOAD_BODY_LIMIT_BYTES) return audioUploadLimiter(c, next);
    if (limit === QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES) return qaArtifactUploadLimiter(c, next);
    if (limit === FILE_WRITE_BODY_LIMIT_BYTES) return fileWriteLimiter(c, next);
    if (limit === AUTOMATION_IMPORT_BODY_LIMIT_BYTES) return automationImportLimiter(c, next);
    if (limit === ATTACHMENT_API_BODY_LIMIT_BYTES) return attachmentLimiter(c, next);
    return defaultLimiter(c, next);
  };
}
