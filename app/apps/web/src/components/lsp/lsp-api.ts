import {
  LSP_QUERY_BODY_LIMIT_BYTES,
  type LspErrorBody,
  LspErrorBodySchema,
  type LspInstallMode,
  type LspManagerStatus,
  LspManagerStatusSchema,
  type LspPendingProposal,
  type LspReadRequest,
  LspReadRequestSchema,
  type LspReadResponse,
  LspReadResponseSchema,
  type LspServerAvailability,
  type LspServerDiscovery,
  type LspUnavailableCode,
} from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";

export function resolveLspServerAvailability(
  server: LspServerDiscovery,
  manager?: Pick<LspManagerStatus, "enabled" | "policyDisabled">,
): LspServerAvailability {
  const platformSupported =
    server.platformSupported ?? server.compatibility !== "unsupported_platform";
  const managerActive = (manager?.enabled ?? true) && !(manager?.policyDisabled ?? false);
  const directDownloadEnabled = server.directDownloadEnabled ?? false;

  let installMode: LspInstallMode;
  if (!platformSupported) {
    installMode = "unsupported";
  } else if (!managerActive) {
    installMode = "disabled";
  } else if (server.installMode !== undefined) {
    installMode =
      server.installMode === "direct" && (!directDownloadEnabled || !server.directInstallSupported)
        ? "manual"
        : server.installMode;
  } else {
    installMode = "manual";
  }

  const queryAvailable =
    platformSupported &&
    managerActive &&
    (server.queryAvailable !== undefined
      ? server.queryAvailable
      : server.installed &&
        server.compatibility === "compatible" &&
        server.runtimeAvailable &&
        server.installState !== "installing" &&
        server.installState !== "pending_approval");

  let unavailableCode: LspUnavailableCode | null;
  if (!platformSupported) {
    unavailableCode = server.unavailableCode ?? "unsupported_platform";
  } else if (!managerActive) {
    unavailableCode = server.unavailableCode ?? "disabled";
  } else if (server.unavailableCode !== undefined) {
    unavailableCode = server.unavailableCode;
  } else if (!server.runtimeAvailable) {
    unavailableCode = "missing_runtime";
  } else if (server.compatibility === "incompatible") {
    unavailableCode = "incompatible";
  } else if (!server.installed) {
    unavailableCode = "not_installed";
  } else {
    unavailableCode = null;
  }

  return {
    platformSupported,
    queryAvailable,
    directDownloadEnabled,
    installMode,
    unavailableCode,
  };
}

export function lspUnavailableReasonText(
  code: LspUnavailableCode | null,
  requiredRuntime?: string | null,
): string | null {
  switch (code) {
    case "unsupported_platform":
      return "이 운영체제에서는 해당 언어 서버를 지원하지 않습니다.";
    case "class_b_off":
      return "전역 안전 스위치로 코드 분석이 비활성화되어 있습니다.";
    case "lsp_off":
      return "서버 실행 환경 설정으로 코드 분석이 비활성화되어 있습니다.";
    case "disabled":
      return "코드 분석이 설정에서 꺼져 있습니다.";
    case "missing_runtime":
      return requiredRuntime
        ? `필수 실행 환경(${requiredRuntime})이 설치되어 있지 않습니다.`
        : "필수 실행 환경이 설치되어 있지 않습니다.";
    case "not_installed":
      return "언어 서버가 아직 설치되어 있지 않습니다.";
    case "incompatible":
      return "설치된 언어 서버 버전이 호환되지 않습니다.";
    case "network_download_not_configured":
      return "직접 내려받기가 설정에서 꺼져 있어 수동 설치가 필요합니다.";
    default:
      return null;
  }
}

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
const REMOTE_CODES = new Set(["lsp_owner_required", "forbidden", "readonly_forbidden"]);
const UNCODED = "unknown_error";

export function classifyLspFailure(status: number, body: LspErrorBody): LspFailure {
  if (REMOTE_CODES.has(body.code)) return { kind: "remote_read_only", code: body.code };
  if (DISABLED_CODES.has(body.code)) {
    return { kind: "disabled", code: body.code, fallback: body.fallback };
  }
  if (body.code === "lsp_not_installed" || body.code === "lsp_incompatible") {
    return { kind: "not_installed", code: body.code, message: body.message };
  }
  if (body.code === UNCODED && status === 404) {
    return { kind: "remote_read_only", code: "route_denied" };
  }
  if (body.code === UNCODED && status === 405) return { kind: "unsupported_server" };
  if (status === 413) {
    return {
      kind: "error",
      status,
      code: "lsp_request_too_large",
      message: body.message,
      fallback: body.fallback,
    };
  }
  return {
    kind: "error",
    status,
    code: body.code,
    message: body.message,
    fallback: body.fallback,
  };
}

export function lspQueryBodyBytes(request: LspReadRequest): number {
  return new TextEncoder().encode(JSON.stringify(request)).length;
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

export function fetchLspStatus(
  signal?: AbortSignal,
  worktreeRoot?: string,
): Promise<LspResult<LspManagerStatus>> {
  const query = worktreeRoot ? `?worktreeRoot=${encodeURIComponent(worktreeRoot)}` : "";
  return call(`/api/lsp/status${query}`, { method: "GET" }, LspManagerStatusSchema, signal);
}

export function rediscoverLsp(
  signal?: AbortSignal,
  worktreeRoot?: string,
): Promise<LspResult<LspManagerStatus>> {
  const query = worktreeRoot ? `?worktreeRoot=${encodeURIComponent(worktreeRoot)}` : "";
  return call(`/api/lsp/rediscover${query}`, { method: "POST" }, LspManagerStatusSchema, signal);
}

export function decideLspInstall(
  { proposal, proposalCard }: LspPendingProposal,
  decision: "approve" | "cancel",
): Promise<LspResult<unknown>> {
  const target = { surfaceId: proposalCard.surfaceId, approvalId: proposal.approvalId };
  return call(
    "/api/lsp/install/action",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(
        decision === "approve"
          ? {
              ...target,
              action: "lsp.install.approve",
              intentHash: proposal.intentHash,
              origin: "owner",
            }
          : { ...target, action: "lsp.install.cancel" },
      ),
    },
    z.unknown(),
    undefined,
  );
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
  const payload = JSON.stringify(body.data);
  if (new TextEncoder().encode(payload).length > LSP_QUERY_BODY_LIMIT_BYTES) {
    return Promise.resolve({
      kind: "error",
      status: 0,
      code: "lsp_request_too_large",
      message: "",
      fallback: null,
    });
  }
  return call(
    "/api/lsp/query",
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: payload,
    },
    LspReadResponseSchema,
    signal,
  );
}
