import { type AfOperationResult, AfStartRefusalDiagnostic } from "@codeden/contracts";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

export interface ApiRequestErrorDetails {
  readonly exitCode?: number;
  readonly stdout?: string;
  readonly stderr?: string;
  readonly timedOut?: boolean;
  readonly diagnostic?: AfStartRefusalDiagnostic;
  readonly currentSha256?: string | null;
  readonly deferReason?: string;
  readonly blockReason?: string;
  readonly botId?: string;
  readonly conflictBody?: unknown;
  readonly capability?: string;
  readonly capabilityReason?: string;
  readonly response?: Response;
}

export function capabilityDetails(payload: unknown): ApiRequestErrorDetails | undefined {
  if (!payload || typeof payload !== "object" || !("error" in payload)) return undefined;
  const error = (payload as { error?: unknown }).error;
  if (!error || typeof error !== "object") return undefined;
  const { code, capability, reason } = error as Record<string, unknown>;
  if (code !== "capability_unavailable" || typeof capability !== "string") return undefined;
  return {
    capability,
    ...(typeof reason === "string" ? { capabilityReason: reason } : {}),
  };
}

export class ApiRequestError extends Error {
  readonly exitCode?: number;
  readonly stdout?: string;
  readonly stderr?: string;
  readonly timedOut?: boolean;
  readonly diagnostic?: AfStartRefusalDiagnostic;
  readonly currentSha256?: string | null;
  readonly deferReason?: string;
  readonly blockReason?: string;
  readonly botId?: string;
  readonly conflictBody?: unknown;
  readonly capability?: string;
  readonly capabilityReason?: string;
  readonly response?: Response;

  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    details?: ApiRequestErrorDetails,
  ) {
    super(message);
    this.name = "ApiRequestError";
    if (details) {
      this.exitCode = details.exitCode;
      this.stdout = details.stdout;
      this.stderr = details.stderr;
      this.timedOut = details.timedOut;
      this.diagnostic = details.diagnostic;
      if ("currentSha256" in details) {
        this.currentSha256 = details.currentSha256;
      }
      if (details.deferReason !== undefined) {
        this.deferReason = details.deferReason;
      }
      if (details.blockReason !== undefined) {
        this.blockReason = details.blockReason;
      }
      if (details.botId !== undefined) {
        this.botId = details.botId;
      }
      if ("conflictBody" in details) {
        this.conflictBody = details.conflictBody;
      }
      if (details.response !== undefined) {
        this.response = details.response;
      }
      if (details.capability !== undefined) {
        this.capability = details.capability;
        this.capabilityReason = details.capabilityReason;
      }
    }
  }
}

export function throwIfAfResultFailed(
  op: string,
  res: AfOperationResult,
  reportsPartial = false,
): void {
  if (res.timedOut) {
    throw new ApiRequestError(200, "af_timeout", `af ${op} timed out`, {
      exitCode: res.code,
      stdout: res.stdout,
      stderr: res.stderr,
      timedOut: true,
    });
  }
  if (res.code !== 0 && !(res.code === 4 && reportsPartial)) {
    const detail = (res.stderr || res.stdout).trim();
    throw new ApiRequestError(
      200,
      "af_failed",
      detail
        ? `af ${op} failed (exit ${res.code}): ${detail}`
        : `af ${op} failed with exit code ${res.code}`,
      {
        exitCode: res.code,
        stdout: res.stdout,
        stderr: res.stderr,
        timedOut: false,
      },
    );
  }
}

function formatAfErrorMessage(
  base: string,
  code: number | null,
  stderr: string,
  stdout: string,
  timedOut: boolean,
): string {
  const detail = (code !== 0 || timedOut ? stderr || stdout : stderr).trim();
  const hasExit = new RegExp(`\\bexit(?:\\s+code)?\\s+${code}\\b`, "i").test(base);
  const withExit = code === null || hasExit ? base : `${base} (exit ${code})`;
  if (!detail || withExit.includes(detail)) return withExit;
  return `${withExit}: ${detail}`;
}

export interface FetcherCallOptions {
  readonly headers?: Record<string, string>;
  readonly signal?: AbortSignal;
}

export interface Fetcher {
  call<T>(
    method: string,
    path: string,
    body?: unknown,
    parse?: (v: unknown) => T,
    opts?: FetcherCallOptions,
  ): Promise<T>;
  get<T>(path: string, parse?: (v: unknown) => T, opts?: FetcherCallOptions): Promise<T>;
  post<T = void>(
    path: string,
    body?: unknown,
    parse?: (v: unknown) => T,
    opts?: FetcherCallOptions,
  ): Promise<T>;
  raw(
    method: string,
    path: string,
    init?: {
      body?: BodyInit;
      contentType?: string;
      acceptConflict?: boolean;
      acceptUnprocessable?: boolean;
      signal?: AbortSignal;
    },
  ): Promise<Response>;
}

export const CONNECTION_ID_HEADER = "X-AF-Connection-Id";

const VISIBLE_ASCII_RE = /^[\x21-\x7e]+$/;

const AUTH_LOSS_FORBIDDEN_CODES = new Set([
  "readonly_forbidden",
  "forbidden_origin",
  "forbidden_host",
  "token_revoked",
]);

export function classifyPlainForbiddenBody(
  rawText: string,
): { code: "forbidden_host" | "forbidden_origin"; message: string } | undefined {
  const trimmed = rawText.trim();
  if (trimmed === "Forbidden host") return { code: "forbidden_host", message: trimmed };
  if (trimmed === "Forbidden origin") return { code: "forbidden_origin", message: trimmed };
  return undefined;
}

const MOBILE_DEVICE_REFUSAL = "This endpoint is not permitted for this mobile session.";

const STANDARD_ALSO_REFUSED_ALL_METHOD_PATH =
  /^\/api\/(?:qa-node|network|secrets|shutdown|files|agent-config|directories|fs|skills\/sync\/trust-key|bots\/backups|studios\/backup|lsp|updates\/deployment|webhooks)(?:$|\/)|^\/api\/sessions\/[^/]+\/agent-config\/loaded(?:$|\/)|^\/api\/providers\/(?:[^/]+\/update|runtime-settings)(?:$|\/)|^\/api\/provider-accounts\/(?:active-env|[^/]+\/impact)(?:$|\/)/;

const STANDARD_ALSO_REFUSED_WRITE_PATH =
  /^\/api\/(?:provider-accounts|qa-evidence|channels\/(?:pairings|connectors|tickets|inbound)|connectors|mcp-marketplace|bots\/(?:import|packs|templates))(?:$|\/)/;

const PHONE_SEND_EXECUTE_PATH = /^\/api\/connectors\/[^/]+\/send-execute$/;

function isStandardAlsoRefusedPath(method: string, pathname: string): boolean {
  if (STANDARD_ALSO_REFUSED_ALL_METHOD_PATH.test(pathname)) return true;
  const upper = method.toUpperCase();
  if (upper === "GET" || upper === "HEAD") return false;
  if (upper === "POST" && PHONE_SEND_EXECUTE_PATH.test(pathname)) return false;
  return STANDARD_ALSO_REFUSED_WRITE_PATH.test(pathname);
}

function isReadonlyMobileForbiddenResponse(
  method: string,
  apiPath: string,
  errCode: string | undefined,
  errMessage: string | undefined,
): boolean {
  if (errCode === "readonly_forbidden" || errCode === "readonly_scope") return true;
  if (errCode !== "forbidden" || errMessage !== MOBILE_DEVICE_REFUSAL) return false;
  const normalized = apiPath.startsWith("/") ? apiPath : `/${apiPath}`;
  const fullPath = normalized.startsWith("/api/") ? normalized : `/api${normalized}`;
  const pathname = new URL(fullPath, "http://127.0.0.1").pathname;
  return !isStandardAlsoRefusedPath(method, pathname);
}

export function normalizeConnectionId(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed !== value) return null;
  if (!VISIBLE_ASCII_RE.test(trimmed)) return null;
  return trimmed;
}

function hasHeaderCaseInsensitive(headers: Record<string, string>, name: string): boolean {
  const target = name.toLowerCase();
  for (const key of Object.keys(headers)) {
    if (key.toLowerCase() === target) return true;
  }
  return false;
}

function isUnauthenticatedApiPath(path: string): boolean {
  return path === "/health" || path.startsWith("/health?");
}

export interface CreateFetcherOptions {
  readonly onUnauthorized?: (code: string) => void;
  readonly getConnectionId?: () => string | null;
  readonly onAuthLoss?: (status: 401 | 403, code?: string) => void;
}

export function createFetcher(
  origin: string,
  onUnauthorizedOrOpts?: ((code: string) => void) | CreateFetcherOptions,
): Fetcher {
  const fetcherOpts: CreateFetcherOptions =
    typeof onUnauthorizedOrOpts === "function"
      ? { onUnauthorized: onUnauthorizedOrOpts }
      : (onUnauthorizedOrOpts ?? {});
  const onUnauthorized = fetcherOpts.onUnauthorized;
  const base = `${origin}/api`;
  async function send(
    method: string,
    path: string,
    headers: Record<string, string>,
    body: BodyInit | undefined,
    opts?: { acceptConflict?: boolean; acceptUnprocessable?: boolean; signal?: AbortSignal },
  ): Promise<Response> {
    const acceptConflict = opts?.acceptConflict ?? false;
    const acceptUnprocessable = opts?.acceptUnprocessable ?? false;
    const signal = opts?.signal;
    const epoch = getComposerDraftAuthEpoch();
    const startConn = useConnectionStore.getState();
    const sentInPeriod = startConn.connectionPeriod;
    const sentHostInstanceId = startConn.hostInstanceId;
    const connectionId = isUnauthenticatedApiPath(path)
      ? null
      : normalizeConnectionId(fetcherOpts.getConnectionId?.());
    const requestHeaders: Record<string, string> =
      connectionId !== null && !hasHeaderCaseInsensitive(headers, CONNECTION_ID_HEADER)
        ? { ...headers, [CONNECTION_ID_HEADER]: connectionId }
        : headers;
    let res: Response;
    try {
      res = await fetch(`${base}${path}`, {
        method,
        credentials: "include",
        headers: requestHeaders,
        body,
        ...(signal ? { signal } : {}),
      });
    } catch (err) {
      if (signal?.aborted) throw err;
      throw new ApiRequestError(0, "network", "Can't reach the Nara server");
    }
    if (
      !res.ok &&
      !(acceptConflict && res.status === 409) &&
      !(acceptUnprocessable && res.status === 422)
    ) {
      let lockedEpoch: number | undefined;
      if (res.status === 401 && epoch === getComposerDraftAuthEpoch()) {
        useConnectionStore.getState().setAuth("unauthorized");
        lockedEpoch = getComposerDraftAuthEpoch();
        fetcherOpts.onAuthLoss?.(401);
      }
      const plainForbiddenClone =
        res.status === 403 && typeof res.clone === "function" ? res.clone() : null;
      const payload = (await res.json().catch(() => null)) as {
        error?:
          | string
          | {
              code?: string;
              message?: string;
              deferReason?: string;
              blockReason?: string;
              botId?: string;
            };
        feature?: string;
        code?: number | null;
        stdout?: string;
        stderr?: string;
        timedOut?: boolean;
        diagnostic?: unknown;
        currentSha256?: string | null;
      } | null;
      const plainForbidden =
        plainForbiddenClone !== null && payload === null
          ? classifyPlainForbiddenBody(await plainForbiddenClone.text().catch(() => ""))
          : undefined;
      const parsedDiagnostic =
        payload?.diagnostic !== undefined
          ? AfStartRefusalDiagnostic.safeParse(payload.diagnostic)
          : null;
      const diagnostic = parsedDiagnostic?.success ? parsedDiagnostic.data : undefined;
      const currentSha256 =
        payload && typeof payload === "object" && "currentSha256" in payload
          ? typeof payload.currentSha256 === "string" || payload.currentSha256 === null
            ? payload.currentSha256
            : undefined
          : undefined;
      const deferReason =
        typeof payload?.error === "object" &&
        payload?.error !== null &&
        typeof payload.error.deferReason === "string"
          ? payload.error.deferReason
          : undefined;
      const blockReason =
        typeof payload?.error === "object" &&
        payload?.error !== null &&
        typeof payload.error.blockReason === "string"
          ? payload.error.blockReason
          : undefined;
      const botId =
        typeof payload?.error === "object" &&
        payload?.error !== null &&
        typeof payload.error.botId === "string" &&
        payload.error.botId.trim().length > 0
          ? payload.error.botId.trim()
          : undefined;
      const conflictBody = res.status === 409 && payload !== null ? payload : undefined;
      const errCode =
        plainForbidden?.code ??
        (typeof payload?.error === "string" ? payload.error : payload?.error?.code);
      const errMessage =
        plainForbidden?.message ??
        (typeof payload?.error === "string"
          ? payload.error === "feature_disabled" && payload.feature
            ? `Feature "${payload.feature}" is disabled`
            : payload.error
          : payload?.error?.message);
      if (res.status === 403 && epoch === getComposerDraftAuthEpoch()) {
        const currentConn = useConnectionStore.getState();
        const isStaleForbiddenHost =
          errCode === "forbidden_host" &&
          !(
            sentInPeriod === currentConn.connectionPeriod &&
            sentHostInstanceId === currentConn.hostInstanceId &&
            currentConn.auth !== "unauthorized"
          );
        if (errCode === "forbidden_host" && !isStaleForbiddenHost) {
          currentConn.markHostOriginExpired(Date.now());
        }
        if (isReadonlyMobileForbiddenResponse(method, path, errCode, errMessage)) {
          useConnectionStore.getState().setViewOnly(sentInPeriod);
        }
        if (
          !isStaleForbiddenHost &&
          errCode !== undefined &&
          AUTH_LOSS_FORBIDDEN_CODES.has(errCode)
        ) {
          fetcherOpts.onAuthLoss?.(403, errCode);
        }
      }
      const hasAfResult =
        (typeof payload?.code === "number" || payload?.code === null) &&
        typeof payload.timedOut === "boolean";
      const fallbackCode = hasAfResult
        ? payload.timedOut
          ? "af_timeout"
          : "af_failed"
        : res.status === 404
          ? "not_found"
          : "http_error";
      const afDetails: ApiRequestErrorDetails | undefined = hasAfResult
        ? {
            exitCode: payload.code ?? undefined,
            stdout: typeof payload.stdout === "string" ? payload.stdout : "",
            stderr: typeof payload.stderr === "string" ? payload.stderr : "",
            timedOut: payload.timedOut,
            ...(diagnostic !== undefined ? { diagnostic } : {}),
            ...(currentSha256 !== undefined ? { currentSha256 } : {}),
            ...(deferReason !== undefined ? { deferReason } : {}),
            ...(blockReason !== undefined ? { blockReason } : {}),
            ...(botId !== undefined ? { botId } : {}),
            ...(conflictBody !== undefined ? { conflictBody } : {}),
          }
        : diagnostic !== undefined ||
            currentSha256 !== undefined ||
            deferReason !== undefined ||
            blockReason !== undefined ||
            botId !== undefined ||
            conflictBody !== undefined
          ? {
              ...(diagnostic !== undefined ? { diagnostic } : {}),
              ...(currentSha256 !== undefined ? { currentSha256 } : {}),
              ...(deferReason !== undefined ? { deferReason } : {}),
              ...(blockReason !== undefined ? { blockReason } : {}),
              ...(botId !== undefined ? { botId } : {}),
              ...(conflictBody !== undefined ? { conflictBody } : {}),
            }
          : undefined;
      const finalMessage =
        hasAfResult && afDetails
          ? formatAfErrorMessage(
              errMessage ??
                (afDetails.timedOut ? `${method} ${path} timed out` : `${method} ${path} failed`),
              afDetails.exitCode ?? null,
              afDetails.stderr ?? "",
              afDetails.stdout ?? "",
              afDetails.timedOut ?? false,
            )
          : (errMessage ?? `${method} ${path} failed (${res.status})`);
      if (
        onUnauthorized &&
        lockedEpoch === getComposerDraftAuthEpoch() &&
        useConnectionStore.getState().auth === "unauthorized"
      ) {
        onUnauthorized(errCode ?? "unauthorized");
      }
      const capabilityInfo = capabilityDetails(payload);
      const details = capabilityInfo ? { ...afDetails, ...capabilityInfo } : afDetails;
      throw new ApiRequestError(
        res.status,
        errCode ?? fallbackCode,
        finalMessage,
        res.status === 403 ? { ...details, response: res } : details,
      );
    }
    return res;
  }
  async function call<T>(
    method: string,
    path: string,
    body?: unknown,
    parse?: (v: unknown) => T,
    opts?: FetcherCallOptions,
  ): Promise<T> {
    const baseHeaders: Record<string, string> =
      body === undefined
        ? { accept: "application/json" }
        : { accept: "application/json", "content-type": "application/json" };
    const headers = opts?.headers ? { ...baseHeaders, ...opts.headers } : baseHeaders;
    const res = await send(
      method,
      path,
      headers,
      body === undefined ? undefined : JSON.stringify(body),
      opts?.signal ? { signal: opts.signal } : undefined,
    );
    if (res.status === 204) return undefined as T;
    const json: unknown = await res.json();
    return parse ? parse(json) : (json as T);
  }
  return {
    call,
    get: (path, parse, opts) => call("GET", path, undefined, parse, opts),
    post: (path, body, parse, opts) => call("POST", path, body ?? {}, parse, opts),
    raw: (method, path, init) =>
      send(
        method,
        path,
        init?.contentType ? { "content-type": init.contentType } : {},
        init?.body,
        init?.acceptConflict || init?.acceptUnprocessable || init?.signal
          ? {
              ...(init.acceptConflict ? { acceptConflict: init.acceptConflict } : {}),
              ...(init.acceptUnprocessable
                ? { acceptUnprocessable: init.acceptUnprocessable }
                : {}),
              ...(init.signal ? { signal: init.signal } : {}),
            }
          : undefined,
      ),
  };
}

/** `ws://` / `wss://` URL for a path on the server. */
export function socketUrl(origin: string, path: string): string {
  return `${origin.replace(/^http/, "ws")}${path}`;
}
