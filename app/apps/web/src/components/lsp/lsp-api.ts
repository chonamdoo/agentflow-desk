import {
  type LspErrorBody,
  LspErrorBodySchema,
  type LspManagerStatus,
  LspManagerStatusSchema,
  type LspReadRequest,
  LspReadRequestSchema,
  type LspReadResponse,
  LspReadResponseSchema,
} from "@codeden/contracts";
import type { z } from "zod";
import { serverOrigin } from "@/lib/api";

export type LspFailure =
  | { readonly kind: "remote_read_only"; readonly code: string }
  | { readonly kind: "disabled"; readonly code: string; readonly fallback: string | null }
  | { readonly kind: "not_installed"; readonly code: string; readonly message: string }
  | { readonly kind: "unsupported_server" }
  | { readonly kind: "cancelled" }
  | { readonly kind: "offline" }
  | {
      readonly kind: "error";
      readonly status: number;
      readonly code: string;
      readonly message: string;
      readonly fallback: string | null;
    };

export type LspResult<T> = { readonly kind: "ready"; readonly data: T } | LspFailure;

const DISABLED_CODES = new Set([
  "lsp_disabled",
  "lsp_policy_disabled",
  "shutting_down",
  "capability_unavailable",
]);
const NON_REMOTE_FORBIDDEN = new Set([
  "estop_active",
  "lsp_write_forbidden",
  "path_traversal_blocked",
  "protected_path_blocked",
  "symlink_escape_blocked",
  "path_escape_blocked",
]);

export function classifyLspFailure(status: number, body: LspErrorBody): LspFailure {
  if (status === 404 || status === 405) return { kind: "unsupported_server" };
  if (status === 403 && !NON_REMOTE_FORBIDDEN.has(body.code)) {
    return { kind: "remote_read_only", code: body.code };
  }
  if (DISABLED_CODES.has(body.code)) {
    return { kind: "disabled", code: body.code, fallback: body.fallback };
  }
  if (body.code === "lsp_not_installed") {
    return { kind: "not_installed", code: body.code, message: body.message };
  }
  return {
    kind: "error",
    status,
    code: body.code,
    message: body.message,
    fallback: body.fallback,
  };
}

async function call<T>(
  path: string,
  init: RequestInit,
  schema: z.ZodType<T>,
  signal: AbortSignal | undefined,
): Promise<LspResult<T>> {
  let res: Response;
  try {
    res = await fetch(`${serverOrigin}${path}`, { ...init, credentials: "include", signal });
  } catch {
    return signal?.aborted ? { kind: "cancelled" } : { kind: "offline" };
  }
  const raw = (await res.json().catch(() => null)) as unknown;
  if (signal?.aborted) return { kind: "cancelled" };
  if (!res.ok) return classifyLspFailure(res.status, LspErrorBodySchema.parse(raw));
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    return {
      kind: "error",
      status: res.status,
      code: "invalid_lsp_payload",
      message: "코드 분석 응답 형식이 올바르지 않습니다.",
      fallback: null,
    };
  }
  return { kind: "ready", data: parsed.data };
}

export function fetchLspStatus(signal?: AbortSignal): Promise<LspResult<LspManagerStatus>> {
  return call("/api/lsp/status", { method: "GET" }, LspManagerStatusSchema, signal);
}

export function rediscoverLsp(signal?: AbortSignal): Promise<LspResult<LspManagerStatus>> {
  return call("/api/lsp/rediscover", { method: "POST" }, LspManagerStatusSchema, signal);
}

export function queryLsp(
  request: LspReadRequest,
  signal?: AbortSignal,
): Promise<LspResult<LspReadResponse>> {
  const body = LspReadRequestSchema.safeParse(request);
  if (!body.success) {
    return Promise.resolve({
      kind: "error",
      status: 0,
      code: "invalid_lsp_request",
      message: "코드 분석 요청 형식이 올바르지 않습니다.",
      fallback: null,
    });
  }
  return call(
    "/api/lsp/query",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body.data),
    },
    LspReadResponseSchema,
    signal,
  );
}
