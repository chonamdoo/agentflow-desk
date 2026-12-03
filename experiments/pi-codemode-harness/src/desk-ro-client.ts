/** Allowlisted read-only Desk MCP tools exposed by `afdesk_ro`. */
export const READONLY_DESK_TOOL_NAMES = [
  "get_project_brief",
  "get_qa_status",
  "list_incomplete_items",
  "get_af_runs",
] as const;

/** Union of the four allowlisted read-only Desk MCP tool names. */
export type ReadOnlyDeskToolName = (typeof READONLY_DESK_TOOL_NAMES)[number];

/** Default maximum HTTP response size accepted from `afdesk_ro` in bytes. */
export const DEFAULT_MAX_RESPONSE_BYTES = 1_048_576;

/** Default HTTP request timeout for `afdesk_ro` calls in milliseconds. */
export const DEFAULT_REQUEST_TIMEOUT_MS = 15_000;

/** Default MCP protocol version header sent to `afdesk_ro`. */
export const DEFAULT_MCP_PROTOCOL_VERSION = "2025-06-18";

const LOOPBACK_HOSTS: ReadonlySet<string> = new Set([
  "127.0.0.1",
  "localhost",
  "::1",
  "[::1]",
]);

const READONLY_DESK_TOOL_SET: ReadonlySet<string> = new Set(READONLY_DESK_TOOL_NAMES);

/** JSON Schema descriptor returned by `tools/list` on `afdesk_ro`. */
export interface DeskRoToolDescriptor {
  name: string;
  description?: string;
  inputSchema?: Record<string, unknown>;
  outputSchema?: Record<string, unknown>;
}

/** Single MCP content item returned by `tools/call`. */
export interface DeskRoContentItem {
  type: string;
  text?: string;
  [key: string]: unknown;
}

/** Normalized `tools/call` response from `afdesk_ro`. */
export interface DeskRoToolCallResult {
  structuredContent?: unknown;
  content: DeskRoContentItem[];
  isError: boolean;
}

/** Configuration options for {@link DeskRoClient}. */
export interface DeskRoClientOptions {
  url: string;
  token: string;
  maxResponseBytes?: number;
  timeoutMs?: number;
  protocolVersion?: string;
}

/** Error raised when `afdesk_ro` returns a non-2xx HTTP status or invalid framing. */
export class DeskRoHttpError extends Error {
  readonly status: number;
  readonly bodyPreview: string;

  constructor(status: number, bodyPreview: string) {
    super(`afdesk_ro HTTP ${status}: ${bodyPreview}`);
    this.name = "DeskRoHttpError";
    this.status = status;
    this.bodyPreview = bodyPreview;
  }
}

/** Error raised when `afdesk_ro` returns a JSON-RPC 2.0 error payload. */
export class DeskRoRpcError extends Error {
  readonly code: number;
  readonly data: unknown;

  constructor(code: number, message: string, data?: unknown) {
    super(`afdesk_ro RPC error ${code}: ${message}`);
    this.name = "DeskRoRpcError";
    this.code = code;
    this.data = data;
  }
}

/** Type guard checking whether a tool name is in the 4-tool read-only Desk allowlist. */
export function isReadOnlyDeskToolName(name: string): name is ReadOnlyDeskToolName {
  return READONLY_DESK_TOOL_SET.has(name);
}

/** Validates that a URL targets HTTP loopback (`127.0.0.1`, `localhost`, or `[::1]`) with no credentials. */
export function assertLoopbackHttpUrl(rawUrl: string): URL {
  if (typeof rawUrl !== "string" || rawUrl.trim().length === 0) {
    throw new Error("AFDESK_RO_URL must be a non-empty loopback HTTP URL");
  }
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    throw new Error(`AFDESK_RO_URL is not a valid URL: ${rawUrl}`);
  }
  if (parsed.protocol !== "http:") {
    throw new Error(`AFDESK_RO_URL must use http: protocol, got ${parsed.protocol}`);
  }
  if (parsed.username !== "" || parsed.password !== "") {
    throw new Error("AFDESK_RO_URL must not embed URL credentials");
  }
  const normalizedHost = parsed.hostname.toLowerCase();
  if (!LOOPBACK_HOSTS.has(normalizedHost)) {
    throw new Error(`AFDESK_RO_URL host must be loopback (127.0.0.1, localhost, [::1]), got ${parsed.hostname}`);
  }
  return parsed;
}

interface JsonRpcResponseEnvelope {
  jsonrpc?: unknown;
  id?: unknown;
  result?: unknown;
  error?: {
    code?: unknown;
    message?: unknown;
    data?: unknown;
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

async function readResponseWithSizeCap(response: Response, maxBytes: number): Promise<string> {
  const declaredLength = response.headers.get("content-length");
  if (declaredLength !== null) {
    const parsedLength = Number(declaredLength);
    if (Number.isFinite(parsedLength) && parsedLength > maxBytes) {
      await response.body?.cancel();
      throw new Error(`afdesk_ro response exceeds size cap (${parsedLength} > ${maxBytes} bytes)`);
    }
  }
  if (!response.body) {
    return "";
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      if (!value) {
        continue;
      }
      totalBytes += value.byteLength;
      if (totalBytes > maxBytes) {
        await reader.cancel();
        throw new Error(`afdesk_ro response exceeds size cap (${totalBytes} > ${maxBytes} bytes)`);
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const combined = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    combined.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return new TextDecoder("utf-8").decode(combined);
}

function normalizeToolDescriptor(raw: unknown): DeskRoToolDescriptor {
  if (!isRecord(raw) || typeof raw.name !== "string" || raw.name.length === 0) {
    throw new Error("afdesk_ro tools/list returned an invalid tool descriptor");
  }
  const descriptor: DeskRoToolDescriptor = { name: raw.name };
  if (typeof raw.description === "string") {
    descriptor.description = raw.description;
  }
  if (isRecord(raw.inputSchema)) {
    descriptor.inputSchema = raw.inputSchema;
  }
  if (isRecord(raw.outputSchema)) {
    descriptor.outputSchema = raw.outputSchema;
  }
  return descriptor;
}

function normalizeContentItems(raw: unknown): DeskRoContentItem[] {
  if (!Array.isArray(raw)) {
    return [];
  }
  const items: DeskRoContentItem[] = [];
  for (const entry of raw) {
    if (isRecord(entry) && typeof entry.type === "string") {
      items.push(entry as DeskRoContentItem);
    }
  }
  return items;
}

/** Strict HTTP JSON-RPC 2.0 client for Desk's loopback `afdesk_ro` MCP server. */
export class DeskRoClient {
  private readonly url: URL;
  private readonly token: string;
  private readonly maxResponseBytes: number;
  private readonly timeoutMs: number;
  private readonly protocolVersion: string;
  private nextRequestId = 1;

  constructor(options: DeskRoClientOptions) {
    this.url = assertLoopbackHttpUrl(options.url);
    if (typeof options.token !== "string" || options.token.trim().length === 0) {
      throw new Error("AFDESK_RO_TOKEN must be a non-empty bearer token");
    }
    const maxBytes = options.maxResponseBytes ?? DEFAULT_MAX_RESPONSE_BYTES;
    if (!Number.isInteger(maxBytes) || maxBytes <= 0) {
      throw new Error("maxResponseBytes must be a positive integer");
    }
    const timeoutMs = options.timeoutMs ?? DEFAULT_REQUEST_TIMEOUT_MS;
    if (!Number.isFinite(timeoutMs) || timeoutMs <= 0) {
      throw new Error("timeoutMs must be a positive number");
    }
    this.token = options.token;
    this.maxResponseBytes = maxBytes;
    this.timeoutMs = timeoutMs;
    this.protocolVersion = options.protocolVersion ?? DEFAULT_MCP_PROTOCOL_VERSION;
  }

  /** Returns the validated loopback URL string used by this client. */
  get endpointUrl(): string {
    return this.url.toString();
  }

  /** Lists MCP tools from `afdesk_ro`, preserving `inputSchema` and `outputSchema`. */
  async listTools(signal?: AbortSignal): Promise<DeskRoToolDescriptor[]> {
    const result = await this.sendJsonRpc("tools/list", {}, signal);
    if (!isRecord(result) || !Array.isArray(result.tools)) {
      throw new Error("afdesk_ro tools/list response missing tools array");
    }
    return result.tools.map(normalizeToolDescriptor);
  }

  /** Invokes a single MCP tool on `afdesk_ro` and returns `structuredContent`, `content`, and `isError`. */
  async callTool(
    name: string,
    args: Record<string, unknown>,
    signal?: AbortSignal,
  ): Promise<DeskRoToolCallResult> {
    if (typeof name !== "string" || name.length === 0) {
      throw new Error("Tool name must be a non-empty string");
    }
    const result = await this.sendJsonRpc(
      "tools/call",
      {
        name,
        arguments: args,
      },
      signal,
    );
    if (!isRecord(result)) {
      throw new Error("afdesk_ro tools/call response must be an object");
    }
    return {
      structuredContent: result.structuredContent,
      content: normalizeContentItems(result.content),
      isError: result.isError === true,
    };
  }

  private async sendJsonRpc(
    method: string,
    params: Record<string, unknown>,
    externalSignal?: AbortSignal,
  ): Promise<unknown> {
    const requestId = this.nextRequestId++;
    const payload = JSON.stringify({
      jsonrpc: "2.0",
      id: requestId,
      method,
      params,
    });
    const controller = new AbortController();
    const onExternalAbort = () => controller.abort(externalSignal?.reason);
    if (externalSignal?.aborted) {
      controller.abort(externalSignal.reason);
    } else if (externalSignal) {
      externalSignal.addEventListener("abort", onExternalAbort, { once: true });
    }
    const timer = setTimeout(() => {
      controller.abort(new Error(`afdesk_ro request timed out after ${this.timeoutMs}ms`));
    }, this.timeoutMs);

    try {
      const response = await fetch(this.url, {
        method: "POST",
        headers: {
          "content-type": "application/json",
          accept: "application/json",
          authorization: `Bearer ${this.token}`,
          "mcp-protocol-version": this.protocolVersion,
        },
        body: payload,
        signal: controller.signal,
      });

      const bodyText = await readResponseWithSizeCap(response, this.maxResponseBytes);
      if (!response.ok) {
        throw new DeskRoHttpError(response.status, bodyText.slice(0, 256));
      }
      let parsed: unknown;
      try {
        parsed = JSON.parse(bodyText);
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        throw new Error(`afdesk_ro returned invalid JSON: ${message}`);
      }
      if (!isRecord(parsed)) {
        throw new Error("afdesk_ro JSON-RPC response must be an object");
      }
      const envelope = parsed as JsonRpcResponseEnvelope;
      if (envelope.jsonrpc !== "2.0") {
        throw new Error(`afdesk_ro JSON-RPC response has invalid version: ${String(envelope.jsonrpc)}`);
      }
      if (envelope.id !== requestId) {
        throw new Error(`afdesk_ro JSON-RPC response id mismatch: expected ${requestId}, got ${String(envelope.id)}`);
      }
      if (envelope.error !== undefined) {
        const code = typeof envelope.error.code === "number" ? envelope.error.code : -32000;
        const message =
          typeof envelope.error.message === "string"
            ? envelope.error.message
            : "Unknown JSON-RPC error";
        throw new DeskRoRpcError(code, message, envelope.error.data);
      }
      return envelope.result;
    } finally {
      clearTimeout(timer);
      externalSignal?.removeEventListener("abort", onExternalAbort);
    }
  }
}

/** Creates a {@link DeskRoClient} from `AFDESK_RO_URL` and `AFDESK_RO_TOKEN` environment variables. */
export function createDeskRoClientFromEnv(
  env: Readonly<Record<string, string | undefined>> = process.env,
  overrides?: Omit<DeskRoClientOptions, "url" | "token">,
): DeskRoClient {
  return new DeskRoClient({
    url: env.AFDESK_RO_URL ?? "",
    token: env.AFDESK_RO_TOKEN ?? "",
    ...overrides,
  });
}
