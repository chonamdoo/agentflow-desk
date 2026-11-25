import { createHash } from "node:crypto";

export interface McpLogRedactedRecord {
  readonly capability?: string;
  readonly event: string;
  readonly bytes?: number;
  readonly status_class?: string;
  readonly code?: string;
  readonly target_ref?: string;
}

export interface McpRedactInput {
  readonly capability?: unknown;
  readonly event?: unknown;
  readonly bytes?: unknown;
  readonly status_class?: unknown;
  readonly statusClass?: unknown;
  readonly code?: unknown;
  readonly url?: unknown;
  readonly target_ref?: unknown;
  readonly [key: string]: unknown;
}

const ALLOWED_ERROR_CODES = new Set([
  "capability_unavailable",
  "unregistered_shim",
  "invalid_manifest",
  "extension_unshipped",
  "internal_error",
  "upstream_error",
  "upstream_unreachable",
  "upstream_http_error",
  "unauthorized",
  "method_not_allowed",
  "bad_request",
  "unsupported_protocol_version",
  "redirect_blocked",
  "invalid_url",
  "invalid_path",
  "request_too_large",
  "rate_limited",
  "mcp_rpc_error",
  "mcp_http_error",
  "mcp_server_not_found",
  "directory_read_not_supported",
  "size_limit_exceeded",
  "sha256_mismatch",
  "size_mismatch",
  "path_download_denied",
  "path_escape",
  "forbidden_path",
  "forbidden_header",
  "host_not_allowed",
  "scheme_not_allowed",
  "port_not_allowed",
  "cross_origin_credentials_blocked",
  "credentials_omit_required",
  "download_source_missing",
  "task_not_found",
  "estop_active",
  "mcp_client_unavailable",
]);

let disableRedactionForTest = false;

export function withMcpRedactionDisabledForTest<T>(fn: () => T | Promise<T>): T | Promise<T> {
  if (process.env.VITEST !== "true") {
    throw new Error("mcp_redaction_override_forbidden_outside_vitest");
  }
  const prev = disableRedactionForTest;
  disableRedactionForTest = true;
  try {
    const out = fn();
    if (out && typeof (out as Promise<T>).finally === "function") {
      return (out as Promise<T>).finally(() => {
        disableRedactionForTest = prev;
      });
    }
    disableRedactionForTest = prev;
    return out;
  } catch (err) {
    disableRedactionForTest = prev;
    throw err;
  }
}

export function isMcpRedactionDisabledForTest(): boolean {
  return process.env.VITEST === "true" && disableRedactionForTest;
}

export function computeMcpTargetRef(url: string): string {
  return createHash("sha256").update(url, "utf8").digest("hex").slice(0, 16);
}

function safeToken(value: unknown, maxLen = 64): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > maxLen) return undefined;
  if (/[\s"'`<>\\]/.test(trimmed)) return undefined;
  if (/^(?:https?:|file:|data:|Bearer\s)/i.test(trimmed)) return undefined;
  return trimmed;
}

function normalizeStatusClass(value: unknown): string | undefined {
  if (typeof value === "number" && Number.isFinite(value)) {
    const bucket = Math.floor(value / 100);
    if (bucket >= 1 && bucket <= 5) return `${bucket}xx`;
    return "unknown";
  }
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (/^[1-5]xx$/.test(trimmed) || trimmed === "unknown") return trimmed;
  }
  return undefined;
}

export function redactMcpTarget(input: McpRedactInput): McpLogRedactedRecord {
  if (isMcpRedactionDisabledForTest()) {
    return input as unknown as McpLogRedactedRecord;
  }
  const capability = safeToken(input.capability, 96);
  const event = safeToken(input.event, 96) ?? "mcp_event";
  const bytes =
    typeof input.bytes === "number" && Number.isInteger(input.bytes) && input.bytes >= 0
      ? input.bytes
      : undefined;
  const statusClass = normalizeStatusClass(input.status_class ?? input.statusClass);
  const code = safeToken(input.code, 64);
  const rawUrl = typeof input.url === "string" && input.url.length > 0 ? input.url : undefined;
  const targetRef = rawUrl ? computeMcpTargetRef(rawUrl) : safeToken(input.target_ref, 16);

  return {
    ...(capability ? { capability } : {}),
    event,
    ...(bytes !== undefined ? { bytes } : {}),
    ...(statusClass ? { status_class: statusClass } : {}),
    ...(code ? { code } : {}),
    ...(targetRef ? { target_ref: targetRef } : {}),
  };
}

export function normalizeStructuredErrorCode(error: unknown, fallback = "internal_error"): string {
  if (error && typeof error === "object") {
    const candidate = (error as { code?: unknown }).code;
    if (typeof candidate === "string" && ALLOWED_ERROR_CODES.has(candidate)) {
      return candidate;
    }
  }
  return fallback;
}

export function redactMcpError(
  error: unknown,
  context: {
    readonly event: string;
    readonly capability?: string;
    readonly url?: string;
    readonly status?: number;
    readonly fallbackCode?: string;
  },
): McpLogRedactedRecord {
  if (isMcpRedactionDisabledForTest()) {
    return {
      event: context.event,
      ...(context.capability ? { capability: context.capability } : {}),
      code: error instanceof Error ? error.message : String(error),
      ...(context.url ? { url: context.url } : {}),
    } as unknown as McpLogRedactedRecord;
  }
  return redactMcpTarget({
    capability: context.capability,
    event: context.event,
    status_class: context.status,
    code: normalizeStructuredErrorCode(error, context.fallbackCode ?? "internal_error"),
    url: context.url,
  });
}
