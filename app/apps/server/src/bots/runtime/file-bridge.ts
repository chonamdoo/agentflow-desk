import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { McpFileDownloadRefWire, McpFileUploadRequiredWire } from "@codeden/contracts";
import * as providersPkg from "@codeden/providers";
import {
  assertDestinationAllowed,
  createSafeEgressGuard,
  SsrfBlockedError,
  type SsrfPolicyOptions,
} from "../../security/ssrf-policy";
import { CredentialBroker } from "../box/credential-broker";
import type { PersistedEstopPort } from "../box/harness-gate";
import { runInImmediateTx } from "../core/bot-validation";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export const MAX_BOT_MCP_FILE_HOSTS = 50;
export const DEFAULT_MAX_FILE_TRANSFER_BYTES = 16 * 1024 * 1024;
export const LARGE_UPLOAD_CREDENTIALS_THRESHOLD_BYTES = 1024 * 1024;

const FORBIDDEN_MCP_FILE_HEADERS = new Set([
  "authorization",
  "cookie",
  "host",
  "content-length",
  "date",
  "user-agent",
]);

export interface RedactMcpTargetInput {
  readonly capability: string;
  readonly event: string;
  readonly url?: string;
  readonly bytes?: number;
  readonly statusClass?: string;
  readonly code?: string;
  readonly [extra: string]: unknown;
}

export interface RedactedMcpTargetLog {
  readonly capability: string;
  readonly event: string;
  readonly bytes: number | null;
  readonly status_class: string | null;
  readonly code: string | null;
  readonly target_ref: string | null;
}

type ProvidersRedactMcpTargetFn = (record: Record<string, unknown>) => RedactedMcpTargetLog;

function resolveProvidersRedactMcpTarget(): ProvidersRedactMcpTargetFn | null {
  const rec = providersPkg as unknown as Record<string, unknown>;
  return typeof rec.redactMcpTarget === "function"
    ? (rec.redactMcpTarget as ProvidersRedactMcpTargetFn)
    : null;
}

export function computeTargetRef(url: string | undefined): string | null {
  if (!url) return null;
  return createHash("sha256").update(url, "utf8").digest("hex").slice(0, 16);
}

export function redactMcpTarget(input: RedactMcpTargetInput): RedactedMcpTargetLog {
  const normalizedInput: Record<string, unknown> = {
    ...input,
    ...(input.statusClass !== undefined ? { status_class: input.statusClass } : {}),
  };
  const providerFn = resolveProvidersRedactMcpTarget();
  if (providerFn) {
    const projected = providerFn(normalizedInput) as Partial<RedactedMcpTargetLog>;
    return {
      capability:
        typeof projected.capability === "string" ? projected.capability : String(input.capability),
      event: typeof projected.event === "string" ? projected.event : String(input.event),
      bytes: typeof projected.bytes === "number" ? projected.bytes : null,
      status_class: typeof projected.status_class === "string" ? projected.status_class : null,
      code: typeof projected.code === "string" ? projected.code : null,
      target_ref: typeof projected.target_ref === "string" ? projected.target_ref : null,
    };
  }
  const nativePath = providersPkg.resolveNativeProviderExec();
  if (nativePath) {
    try {
      const stdout = execFileSync(nativePath, ["redact-mcp-target", "--stdin"], {
        input: JSON.stringify(input),
        encoding: "utf8",
        timeout: 2_000,
        stdio: ["pipe", "pipe", "pipe"],
        windowsHide: true,
      });
      const parsed = JSON.parse(stdout) as Partial<RedactedMcpTargetLog>;
      if (typeof parsed.capability === "string" && typeof parsed.event === "string") {
        return {
          capability: parsed.capability,
          event: parsed.event,
          bytes: typeof parsed.bytes === "number" ? parsed.bytes : null,
          status_class: typeof parsed.status_class === "string" ? parsed.status_class : null,
          code: typeof parsed.code === "string" ? parsed.code : null,
          target_ref: typeof parsed.target_ref === "string" ? parsed.target_ref : null,
        };
      }
    } catch (err) {
      void err;
    }
  }
  return {
    capability: String(input.capability),
    event: String(input.event),
    bytes: typeof input.bytes === "number" && Number.isFinite(input.bytes) ? input.bytes : null,
    status_class: typeof input.statusClass === "string" ? input.statusClass : null,
    code: typeof input.code === "string" ? input.code : null,
    target_ref: computeTargetRef(typeof input.url === "string" ? input.url : undefined),
  };
}

export class McpFileBridgeError extends Error {
  readonly code: string;
  readonly redactedLog: RedactedMcpTargetLog;

  constructor(code: string, event: string, url?: string, bytes?: number) {
    super(code);
    this.name = "McpFileBridgeError";
    this.code = code;
    this.redactedLog = redactMcpTarget({
      capability: "io.modelcontextprotocol/files",
      event,
      url,
      bytes,
      statusClass: "error",
      code,
    });
  }
}

export function ensureBotMcpFileHostsSchema(db: DatabaseSync, skipSchemaInit = false): void {
  bootstrapBotSchemaIfMissing(
    db,
    ["bot_mcp_file_hosts"],
    (database) => {
      database.exec(`
        CREATE TABLE IF NOT EXISTS bot_mcp_file_hosts (
          bot_id TEXT NOT NULL REFERENCES bots(bot_id),
          host TEXT NOT NULL,
          created_at INTEGER NOT NULL,
          PRIMARY KEY (bot_id, host)
        );
      `);
    },
    { skipSchemaInit },
  );
}

export function normalizeAllowedFileHost(rawHost: string): string {
  const trimmed = rawHost.trim().toLowerCase().replace(/\.+$/, "");
  if (trimmed.length === 0 || /[\0\r\n/@\\?\s#:]/.test(trimmed)) {
    throw new McpFileBridgeError("invalid_host", "register_host");
  }
  return trimmed;
}

export function registerBotMcpFileHost(
  db: DatabaseSync,
  input: { readonly botId: string; readonly host: string; readonly nowMs?: number },
): void {
  const normalizedHost = normalizeAllowedFileHost(input.host);
  const nowMs = input.nowMs ?? Date.now();
  runInImmediateTx(db, () => {
    const existing = db
      .prepare("SELECT 1 AS hit FROM bot_mcp_file_hosts WHERE bot_id = ? AND host = ?")
      .get(input.botId, normalizedHost);
    if (existing) return;
    const cntRow = db
      .prepare("SELECT COUNT(*) AS cnt FROM bot_mcp_file_hosts WHERE bot_id = ?")
      .get(input.botId) as { cnt: number };
    if (cntRow.cnt >= MAX_BOT_MCP_FILE_HOSTS) {
      throw new McpFileBridgeError("file_host_limit_exceeded", "register_host");
    }
    db.prepare("INSERT INTO bot_mcp_file_hosts (bot_id, host, created_at) VALUES (?, ?, ?)").run(
      input.botId,
      normalizedHost,
      nowMs,
    );
  });
}

export function isBotMcpFileHostAllowed(
  db: DatabaseSync,
  botId: string,
  hostname: string,
): boolean {
  const normalized = hostname.trim().toLowerCase().replace(/\.+$/, "");
  const row = db
    .prepare("SELECT 1 AS hit FROM bot_mcp_file_hosts WHERE bot_id = ? AND host = ?")
    .get(botId, normalized);
  return Boolean(row);
}

export function assertAllowedFileHeaders(
  headers: Readonly<Record<string, string>> | undefined,
): void {
  if (!headers) return;
  for (const key of Object.keys(headers)) {
    if (FORBIDDEN_MCP_FILE_HEADERS.has(key.trim().toLowerCase())) {
      throw new McpFileBridgeError("forbidden_header", "header_check");
    }
  }
}

export function assertUploadCredentialsAllowed(input: {
  readonly credentials: "omit" | "include";
  readonly targetUrl: URL;
  readonly connectorOrigin?: string;
  readonly byteLength: number;
  readonly totalUploadsInBatch: number;
}): void {
  if (input.credentials === "omit") return;
  if (
    input.totalUploadsInBatch > 1 ||
    input.byteLength > LARGE_UPLOAD_CREDENTIALS_THRESHOLD_BYTES
  ) {
    throw new McpFileBridgeError(
      "credentials_omit_required",
      "upload_credentials",
      input.targetUrl.toString(),
    );
  }
  if (!input.connectorOrigin) {
    throw new McpFileBridgeError(
      "cross_origin_credentials_blocked",
      "upload_credentials",
      input.targetUrl.toString(),
    );
  }
  let parsedConnector: URL;
  try {
    parsedConnector = new URL(input.connectorOrigin);
  } catch {
    throw new McpFileBridgeError(
      "cross_origin_credentials_blocked",
      "upload_credentials",
      input.targetUrl.toString(),
    );
  }
  if (parsedConnector.origin !== input.targetUrl.origin) {
    throw new McpFileBridgeError(
      "cross_origin_credentials_blocked",
      "upload_credentials",
      input.targetUrl.toString(),
    );
  }
}

export type FileBridgeFetch = (
  url: string,
  init: {
    readonly method: string;
    readonly headers: Record<string, string>;
    readonly body?: Uint8Array;
    readonly redirect: "manual";
    readonly credentials?: "omit" | "include";
    readonly signal?: AbortSignal;
  },
) => Promise<Response>;

export interface McpFileBridgeOptions {
  readonly db: DatabaseSync;
  readonly persistedEstop: PersistedEstopPort;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly fetchFn?: FileBridgeFetch;
  readonly skipSchemaInit?: boolean;
  readonly onTrace?: (entry: RedactedMcpTargetLog) => void;
}

export interface FileUploadExecutionResult {
  readonly requestState: string;
  readonly uploaded: ReadonlyArray<{
    readonly field: string;
    readonly sha256: string;
    readonly bytes: number;
    readonly status: number;
  }>;
}

export interface FileDownloadExecutionResult {
  readonly uri: string;
  readonly bytes: Buffer;
  readonly sha256: string;
  readonly size: number;
  readonly mimeType?: string;
}

export class McpFileBridge {
  private readonly db: DatabaseSync;
  private readonly broker: CredentialBroker;
  private readonly ssrfOptions: SsrfPolicyOptions;
  private readonly fetchFn: FileBridgeFetch;
  private readonly onTrace?: (entry: RedactedMcpTargetLog) => void;

  constructor(opts: McpFileBridgeOptions) {
    this.db = opts.db;
    this.broker = new CredentialBroker({ persistedEstop: opts.persistedEstop });
    this.ssrfOptions = opts.ssrfOptions ?? {};
    this.fetchFn =
      opts.fetchFn ??
      ((url, init) =>
        fetch(url, {
          method: init.method,
          headers: init.headers,
          body: init.body ? new Uint8Array(init.body) : undefined,
          redirect: init.redirect,
          credentials: init.credentials,
          signal: init.signal,
        }));
    this.onTrace = opts.onTrace;
    ensureBotMcpFileHostsSchema(opts.db, opts.skipSchemaInit === true);
  }

  private emitTrace(entry: RedactedMcpTargetLog): void {
    this.onTrace?.(entry);
  }

  private assertNotEstopped(event: string, url?: string): void {
    if (this.broker.isEstopped) {
      throw new McpFileBridgeError("estop_active", event, url);
    }
  }

  private async validateTargetUrl(botId: string, rawUrl: string, event: string): Promise<URL> {
    let parsed: URL;
    try {
      parsed = new URL(rawUrl);
    } catch {
      throw new McpFileBridgeError("invalid_url", event, rawUrl);
    }
    if (parsed.protocol !== "https:") {
      throw new McpFileBridgeError("scheme_not_allowed", event, rawUrl);
    }
    if (parsed.port !== "" && parsed.port !== "443") {
      throw new McpFileBridgeError("port_not_allowed", event, rawUrl);
    }
    if (parsed.username || parsed.password) {
      throw new McpFileBridgeError("invalid_url", event, rawUrl);
    }
    if (!isBotMcpFileHostAllowed(this.db, botId, parsed.hostname)) {
      throw new McpFileBridgeError("host_not_allowed", event, rawUrl);
    }
    try {
      const validated = await assertDestinationAllowed(rawUrl, this.ssrfOptions);
      createSafeEgressGuard([validated], this.ssrfOptions);
      return validated.url;
    } catch (err) {
      const code = err instanceof SsrfBlockedError ? err.code : "non_public_host";
      throw new McpFileBridgeError(code, event, rawUrl);
    }
  }

  async uploadRequiredFiles(input: {
    readonly botId: string;
    readonly wire: McpFileUploadRequiredWire;
    readonly payloadsByField: Readonly<Record<string, Buffer>>;
    readonly connectorOrigin?: string;
    readonly extraHeaders?: Readonly<Record<string, string>>;
    readonly signal?: AbortSignal;
  }): Promise<FileUploadExecutionResult> {
    this.assertNotEstopped("file_upload");
    assertAllowedFileHeaders(input.extraHeaders);

    const uploaded: Array<{ field: string; sha256: string; bytes: number; status: number }> = [];
    const totalUploads = input.wire.uploads.length;

    for (const spec of input.wire.uploads) {
      this.assertNotEstopped("file_upload", spec.url);
      const data = input.payloadsByField[spec.field];
      if (!data) {
        throw new McpFileBridgeError("missing_upload_payload", "file_upload", spec.url);
      }
      const maxBytes = spec.maxBytes ?? DEFAULT_MAX_FILE_TRANSFER_BYTES;
      if (data.length > maxBytes) {
        throw new McpFileBridgeError("size_limit_exceeded", "file_upload", spec.url, data.length);
      }

      const validatedUrl = await this.validateTargetUrl(input.botId, spec.url, "file_upload");
      assertUploadCredentialsAllowed({
        credentials: spec.credentials,
        targetUrl: validatedUrl,
        connectorOrigin: input.connectorOrigin,
        byteLength: data.length,
        totalUploadsInBatch: totalUploads,
      });

      const sha256 = createHash("sha256").update(data).digest("hex");
      let response: Response;
      try {
        response = await this.fetchFn(validatedUrl.toString(), {
          method: spec.method,
          headers: { ...(input.extraHeaders ?? {}) },
          body: new Uint8Array(data),
          redirect: "manual",
          credentials: spec.credentials,
          signal: input.signal,
        });
      } catch {
        const err = new McpFileBridgeError("upstream_error", "file_upload", spec.url, data.length);
        this.emitTrace(err.redactedLog);
        throw err;
      }

      if (response.status >= 300 && response.status < 400) {
        const err = new McpFileBridgeError(
          "redirect_blocked",
          "file_upload",
          spec.url,
          data.length,
        );
        this.emitTrace(err.redactedLog);
        throw err;
      }
      if (!response.ok) {
        const err = new McpFileBridgeError(
          "upstream_http_error",
          "file_upload",
          spec.url,
          data.length,
        );
        this.emitTrace(err.redactedLog);
        throw err;
      }

      this.emitTrace(
        redactMcpTarget({
          capability: "io.modelcontextprotocol/files",
          event: "file_upload_ok",
          url: spec.url,
          bytes: data.length,
          statusClass: "2xx",
          code: "ok",
        }),
      );
      uploaded.push({
        field: spec.field,
        sha256,
        bytes: data.length,
        status: response.status,
      });
    }

    return {
      requestState: input.wire.requestState,
      uploaded,
    };
  }

  async downloadFile(input: {
    readonly botId: string;
    readonly ref: McpFileDownloadRefWire;
    readonly maxBytes?: number;
    readonly extraHeaders?: Readonly<Record<string, string>>;
    readonly signal?: AbortSignal;
  }): Promise<FileDownloadExecutionResult> {
    if (!input.ref.url) {
      throw new McpFileBridgeError("download_url_missing", "file_download");
    }
    this.assertNotEstopped("file_download", input.ref.url);
    assertAllowedFileHeaders(input.extraHeaders);

    const validatedUrl = await this.validateTargetUrl(input.botId, input.ref.url, "file_download");
    const maxBytes = Math.max(
      1,
      Math.min(input.maxBytes ?? DEFAULT_MAX_FILE_TRANSFER_BYTES, DEFAULT_MAX_FILE_TRANSFER_BYTES),
    );

    let response: Response;
    try {
      response = await this.fetchFn(validatedUrl.toString(), {
        method: "GET",
        headers: { ...(input.extraHeaders ?? {}) },
        redirect: "manual",
        credentials: "omit",
        signal: input.signal,
      });
    } catch {
      const err = new McpFileBridgeError("upstream_error", "file_download", input.ref.url);
      this.emitTrace(err.redactedLog);
      throw err;
    }

    if (response.status >= 300 && response.status < 400) {
      const err = new McpFileBridgeError("redirect_blocked", "file_download", input.ref.url);
      this.emitTrace(err.redactedLog);
      throw err;
    }
    if (!response.ok) {
      const err = new McpFileBridgeError("upstream_http_error", "file_download", input.ref.url);
      this.emitTrace(err.redactedLog);
      throw err;
    }

    const hasher = createHash("sha256");
    const chunks: Buffer[] = [];
    let totalBytes = 0;

    if (response.body) {
      const reader = response.body.getReader();
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          if (!value) continue;
          totalBytes += value.byteLength;
          if (totalBytes > maxBytes) {
            await reader.cancel().catch((cancelErr) => {
              void cancelErr;
            });
            const err = new McpFileBridgeError(
              "size_limit_exceeded",
              "file_download",
              input.ref.url,
              totalBytes,
            );
            this.emitTrace(err.redactedLog);
            throw err;
          }
          const buf = Buffer.from(value.buffer, value.byteOffset, value.byteLength);
          hasher.update(buf);
          chunks.push(buf);
        }
      } finally {
        reader.releaseLock();
      }
    } else {
      const buf = Buffer.from(await response.arrayBuffer());
      totalBytes = buf.length;
      if (totalBytes > maxBytes) {
        const err = new McpFileBridgeError(
          "size_limit_exceeded",
          "file_download",
          input.ref.url,
          totalBytes,
        );
        this.emitTrace(err.redactedLog);
        throw err;
      }
      hasher.update(buf);
      chunks.push(buf);
    }

    if (input.ref.size !== undefined && totalBytes !== input.ref.size) {
      const err = new McpFileBridgeError(
        "size_mismatch",
        "file_download",
        input.ref.url,
        totalBytes,
      );
      this.emitTrace(err.redactedLog);
      throw err;
    }

    const digest = hasher.digest("hex");
    if (input.ref.sha256 !== undefined && digest !== input.ref.sha256.toLowerCase()) {
      const err = new McpFileBridgeError(
        "sha256_mismatch",
        "file_download",
        input.ref.url,
        totalBytes,
      );
      this.emitTrace(err.redactedLog);
      throw err;
    }

    const fullBytes = Buffer.concat(chunks);
    this.emitTrace(
      redactMcpTarget({
        capability: "io.modelcontextprotocol/files",
        event: "file_download_ok",
        url: input.ref.url,
        bytes: totalBytes,
        statusClass: "2xx",
        code: "ok",
      }),
    );

    return {
      uri: input.ref.uri,
      bytes: fullBytes,
      sha256: digest,
      size: totalBytes,
      ...(input.ref.mimeType ? { mimeType: input.ref.mimeType } : {}),
    };
  }
}
