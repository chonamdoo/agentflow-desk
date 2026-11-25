import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  closeSync,
  constants as fsConstants,
  fstatSync,
  lstatSync,
  openSync,
  readSync,
  realpathSync,
} from "node:fs";
import { request as httpsRequest } from "node:https";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { McpFileDownloadRefWire, McpFileUploadRequiredWire } from "@codeden/contracts";
import * as providersPkg from "@codeden/providers";
import {
  assertDestinationAllowed,
  createSafeEgressGuard,
  type SafeEgressGuard,
  SsrfBlockedError,
  type SsrfPolicyOptions,
} from "../../security/ssrf-policy";
import { CredentialBroker } from "../box/credential-broker";
import type { PersistedEstopPort } from "../box/harness-gate";
import { runInImmediateTx } from "../core/bot-validation";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import type { NormalizedMcpToolResult, OutboundMcpClient } from "../mcp-client";
import { type ArtifactVault, MemoryArtifactVault } from "../receipts/receipt-validators";
import { storeDeliverableArtifact } from "./bot-run-shared";

export const MAX_BOT_MCP_FILE_HOSTS = 50;
const DEFAULT_MAX_FILE_TRANSFER_BYTES = 16 * 1024 * 1024;
const DEFAULT_FILE_TRANSFER_TIMEOUT_MS = 30_000;
const LARGE_UPLOAD_CREDENTIALS_THRESHOLD_BYTES = 1024 * 1024;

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

function computeTargetRef(url: string | undefined): string | null {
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
    } catch {
      return {
        capability: String(input.capability),
        event: String(input.event),
        bytes: typeof input.bytes === "number" && Number.isFinite(input.bytes) ? input.bytes : null,
        status_class: typeof input.statusClass === "string" ? input.statusClass : null,
        code: typeof input.code === "string" ? input.code : null,
        target_ref: computeTargetRef(typeof input.url === "string" ? input.url : undefined),
      };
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

function normalizeAllowedFileHost(rawHost: string): string {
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

function assertAllowedFileHeaders(headers: Readonly<Record<string, string>> | undefined): void {
  if (!headers) return;
  for (const key of Object.keys(headers)) {
    if (FORBIDDEN_MCP_FILE_HEADERS.has(key.trim().toLowerCase())) {
      throw new McpFileBridgeError("forbidden_header", "header_check");
    }
  }
}

function assertUploadCredentialsAllowed(input: {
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
    readonly egressGuard?: SafeEgressGuard;
  },
) => Promise<Response>;

export interface McpFileBridgeOptions {
  readonly db: DatabaseSync;
  readonly persistedEstop: PersistedEstopPort;
  readonly vault?: ArtifactVault;
  readonly mcpClient?: Pick<OutboundMcpClient, "callTool">;
  readonly resolveConnectorOrigin?: (botId: string, serverId?: string) => string | undefined;
  readonly allowedDownloadRoots?: readonly string[];
  readonly resolveAllowedDownloadRoots?: (botId: string) => readonly string[];
  readonly isPathDownloadAllowed?: (botId: string, canonicalPath: string) => boolean;
  readonly defaultMaxBytes?: number;
  readonly transferTimeoutMs?: number;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly fetchFn?: FileBridgeFetch;
  readonly skipSchemaInit?: boolean;
  readonly onTrace?: (entry: RedactedMcpTargetLog) => void;
}

export interface FileUploadExecutionResult {
  readonly uploaded: ReadonlyArray<{
    readonly field: string;
    readonly sha256: string;
    readonly bytes: number;
    readonly status: number;
  }>;
  readonly resumed?: NormalizedMcpToolResult;
}

export interface FileDownloadExecutionResult {
  readonly uri: string;
  readonly vaultRef: string;
  readonly sha256: string;
  readonly size: number;
  readonly mimeType?: string;
}

function linkAbortSignal(parent: AbortSignal | undefined, child: AbortController): () => void {
  if (!parent) return () => undefined;
  if (parent.aborted) {
    child.abort(parent.reason);
    return () => undefined;
  }
  const onAbort = () => child.abort(parent.reason);
  parent.addEventListener("abort", onAbort, { once: true });
  return () => parent.removeEventListener("abort", onAbort);
}

function executePinnedHttpsTransfer(input: {
  readonly url: URL;
  readonly guard: SafeEgressGuard;
  readonly method: string;
  readonly headers: Record<string, string>;
  readonly body?: Uint8Array;
  readonly maxResponseBytes: number;
  readonly timeoutMs: number;
  readonly signal?: AbortSignal;
}): Promise<{ readonly status: number; readonly body: Buffer }> {
  return new Promise((resolvePromise, rejectPromise) => {
    let settled = false;
    const finishResolve = (val: { status: number; body: Buffer }) => {
      if (settled) return;
      settled = true;
      clearTimeout(deadlineTimer);
      cleanupAbort();
      resolvePromise(val);
    };
    const finishReject = (code: string) => {
      if (settled) return;
      settled = true;
      clearTimeout(deadlineTimer);
      cleanupAbort();
      rejectPromise(new Error(code));
    };

    const req = httpsRequest(
      input.url,
      {
        method: input.method,
        headers: input.headers,
        lookup: input.guard.lookup,
        agent: false,
        servername: input.url.hostname,
      },
      (res) => {
        const status = res.statusCode ?? 0;
        if (status >= 300 && status < 400) {
          res.destroy();
          req.destroy();
          finishReject("redirect_blocked");
          return;
        }
        if (status < 200 || status >= 300) {
          res.destroy();
          req.destroy();
          finishReject("upstream_http_error");
          return;
        }
        const rawContentLength = res.headers["content-length"];
        const contentLengthVal = Array.isArray(rawContentLength)
          ? rawContentLength[0]
          : rawContentLength;
        if (contentLengthVal !== undefined) {
          const parsedLength = Number.parseInt(contentLengthVal, 10);
          if (Number.isFinite(parsedLength) && parsedLength > input.maxResponseBytes) {
            res.destroy();
            req.destroy();
            finishReject("size_limit_exceeded");
            return;
          }
        }
        const chunks: Buffer[] = [];
        let totalBytes = 0;
        res.on("data", (chunk: Buffer) => {
          if (settled) return;
          totalBytes += chunk.length;
          if (totalBytes > input.maxResponseBytes) {
            res.destroy();
            req.destroy();
            finishReject("size_limit_exceeded");
            return;
          }
          chunks.push(chunk);
        });
        res.on("error", () => finishReject("upstream_error"));
        res.on("end", () => {
          finishResolve({ status, body: Buffer.concat(chunks) });
        });
      },
    );

    const deadlineTimer = setTimeout(() => {
      req.destroy();
      finishReject("transfer_timeout");
    }, input.timeoutMs);
    deadlineTimer.unref?.();

    const onAbort = () => {
      req.destroy();
      finishReject("transfer_aborted");
    };
    let cleanupAbort: () => void = () => undefined;
    if (input.signal) {
      if (input.signal.aborted) {
        req.destroy();
        finishReject("transfer_aborted");
        return;
      }
      input.signal.addEventListener("abort", onAbort, { once: true });
      cleanupAbort = () => input.signal?.removeEventListener("abort", onAbort);
    }

    req.on("error", () => finishReject("upstream_error"));
    if (input.body) {
      req.write(input.body);
    }
    req.end();
  });
}

async function readResponseBounded(
  response: Response,
  maxBytes: number,
  url: string,
  event: string,
): Promise<Buffer> {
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
          await reader.cancel().catch(() => undefined);
          throw new McpFileBridgeError("size_limit_exceeded", event, url, totalBytes);
        }
        chunks.push(Buffer.from(value.buffer, value.byteOffset, value.byteLength));
      }
    } finally {
      reader.releaseLock();
    }
    return Buffer.concat(chunks);
  }

  const buf = Buffer.from(await response.arrayBuffer());
  if (buf.length > maxBytes) {
    throw new McpFileBridgeError("size_limit_exceeded", event, url, buf.length);
  }
  return buf;
}

function assertSafeVerifiedFileInRoots(rawPath: string, allowedRoots: readonly string[]): string {
  if (!rawPath || /[\0\r\n]/.test(rawPath)) {
    throw new McpFileBridgeError("invalid_path", "file_download_path");
  }
  if (providersPkg.isSecretPath(rawPath) || providersPkg.isProviderLoginFile(rawPath)) {
    throw new McpFileBridgeError("forbidden_path", "file_download_path");
  }
  if (!isAbsolute(rawPath) || allowedRoots.length === 0) {
    throw new McpFileBridgeError("path_download_denied", "file_download_path");
  }

  for (const rootCandidate of allowedRoots) {
    let rootStat: ReturnType<typeof lstatSync>;
    try {
      rootStat = lstatSync(rootCandidate);
    } catch {
      continue;
    }
    if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
      continue;
    }
    const canonicalRoot = realpathSync(rootCandidate);
    const unresolvedRoot = resolve(rootCandidate);
    const unresolvedTarget = resolve(rawPath);
    const unresolvedRel = relative(unresolvedRoot, unresolvedTarget);
    const canonicalRel = relative(canonicalRoot, unresolvedTarget);
    const rel =
      unresolvedRel !== "" && !unresolvedRel.startsWith("..") && !isAbsolute(unresolvedRel)
        ? unresolvedRel
        : canonicalRel;
    if (rel === "" || rel.startsWith("..") || isAbsolute(rel)) {
      continue;
    }
    const segments = rel.split(sep).filter((s) => s.length > 0);
    if (segments.length === 0) continue;

    let cursor = canonicalRoot;
    let symlinkHit = false;
    for (const seg of segments) {
      if (seg === "." || seg === "..") {
        symlinkHit = true;
        break;
      }
      cursor = join(cursor, seg);
      try {
        const st = lstatSync(cursor);
        if (st.isSymbolicLink()) {
          symlinkHit = true;
          break;
        }
      } catch {
        symlinkHit = true;
        break;
      }
    }
    if (symlinkHit) {
      throw new McpFileBridgeError("path_escape", "file_download_path");
    }
    const canonicalTarget = realpathSync(cursor);
    if (!canonicalTarget.startsWith(`${canonicalRoot}${sep}`)) {
      throw new McpFileBridgeError("path_escape", "file_download_path");
    }
    if (
      providersPkg.isSecretPath(canonicalTarget) ||
      providersPkg.isProviderLoginFile(canonicalTarget)
    ) {
      throw new McpFileBridgeError("forbidden_path", "file_download_path");
    }
    return canonicalTarget;
  }

  throw new McpFileBridgeError("path_download_denied", "file_download_path");
}

function readLocalFileBounded(filePath: string, maxBytes: number): Buffer {
  const fd = openSync(filePath, fsConstants.O_RDONLY);
  try {
    const st = fstatSync(fd);
    if (!st.isFile()) {
      throw new McpFileBridgeError("path_download_denied", "file_download_path");
    }
    if (st.size > maxBytes) {
      throw new McpFileBridgeError("size_limit_exceeded", "file_download_path", undefined, st.size);
    }
    const chunks: Buffer[] = [];
    const buf = Buffer.allocUnsafe(65_536);
    let total = 0;
    let offset = 0;
    while (true) {
      const n = readSync(fd, buf, 0, buf.length, offset);
      if (n === 0) break;
      total += n;
      if (total > maxBytes) {
        throw new McpFileBridgeError("size_limit_exceeded", "file_download_path", undefined, total);
      }
      chunks.push(Buffer.from(buf.subarray(0, n)));
      offset += n;
    }
    return Buffer.concat(chunks);
  } finally {
    closeSync(fd);
  }
}

export class McpFileBridge {
  private readonly db: DatabaseSync;
  private readonly broker: CredentialBroker;
  private readonly vault: ArtifactVault;
  private readonly mcpClient?: Pick<OutboundMcpClient, "callTool">;
  private readonly resolveConnectorOrigin?: (
    botId: string,
    serverId?: string,
  ) => string | undefined;
  private readonly allowedDownloadRoots: readonly string[];
  private readonly resolveAllowedDownloadRoots?: (botId: string) => readonly string[];
  private readonly isPathDownloadAllowed?: (botId: string, canonicalPath: string) => boolean;
  private readonly defaultMaxBytes: number;
  private readonly transferTimeoutMs: number;
  private readonly ssrfOptions: SsrfPolicyOptions;
  private readonly customFetchFn?: FileBridgeFetch;
  private readonly onTrace?: (entry: RedactedMcpTargetLog) => void;

  constructor(opts: McpFileBridgeOptions) {
    this.db = opts.db;
    this.broker = new CredentialBroker({ persistedEstop: opts.persistedEstop });
    this.vault = opts.vault ?? new MemoryArtifactVault();
    this.mcpClient = opts.mcpClient;
    this.resolveConnectorOrigin = opts.resolveConnectorOrigin;
    this.allowedDownloadRoots = opts.allowedDownloadRoots ?? [];
    this.resolveAllowedDownloadRoots = opts.resolveAllowedDownloadRoots;
    this.isPathDownloadAllowed = opts.isPathDownloadAllowed;
    this.defaultMaxBytes = Math.max(
      1,
      Math.min(
        opts.defaultMaxBytes ?? DEFAULT_MAX_FILE_TRANSFER_BYTES,
        DEFAULT_MAX_FILE_TRANSFER_BYTES,
      ),
    );
    this.transferTimeoutMs = Math.max(
      25,
      opts.transferTimeoutMs ?? DEFAULT_FILE_TRANSFER_TIMEOUT_MS,
    );
    this.ssrfOptions = opts.ssrfOptions ?? {};
    this.customFetchFn = opts.fetchFn;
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

  private async validateTargetUrl(
    botId: string,
    rawUrl: string,
    event: string,
  ): Promise<{ readonly url: URL; readonly guard: SafeEgressGuard }> {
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
      const guard = createSafeEgressGuard([validated], this.ssrfOptions);
      return { url: validated.url, guard };
    } catch (err) {
      const code = err instanceof SsrfBlockedError ? err.code : "non_public_host";
      throw new McpFileBridgeError(code, event, rawUrl);
    }
  }

  private async runBoundedUrlTransfer(input: {
    readonly botId: string;
    readonly rawUrl: string;
    readonly method: string;
    readonly headers: Record<string, string>;
    readonly body?: Uint8Array;
    readonly credentials: "omit" | "include";
    readonly maxResponseBytes: number;
    readonly timeoutMs: number;
    readonly event: string;
    readonly signal?: AbortSignal;
    readonly beforeSend?: (validatedUrl: URL) => void;
  }): Promise<{ readonly status: number; readonly body: Buffer }> {
    const controller = new AbortController();
    const unlinkAbort = linkAbortSignal(input.signal, controller);
    let timedOut = false;
    const startedAt = Date.now();
    const deadlineTimer = setTimeout(() => {
      timedOut = true;
      controller.abort(new Error("transfer_timeout"));
    }, input.timeoutMs);
    deadlineTimer.unref?.();

    const raceWithDeadline = <T>(promise: Promise<T>): Promise<T> =>
      new Promise<T>((resolvePromise, rejectPromise) => {
        if (controller.signal.aborted) {
          rejectPromise(
            new McpFileBridgeError(
              timedOut ? "transfer_timeout" : "transfer_aborted",
              input.event,
              input.rawUrl,
            ),
          );
          return;
        }
        const onAbort = () => {
          rejectPromise(
            new McpFileBridgeError(
              timedOut ? "transfer_timeout" : "transfer_aborted",
              input.event,
              input.rawUrl,
            ),
          );
        };
        controller.signal.addEventListener("abort", onAbort, { once: true });
        promise.then(
          (value) => {
            controller.signal.removeEventListener("abort", onAbort);
            resolvePromise(value);
          },
          (err) => {
            controller.signal.removeEventListener("abort", onAbort);
            rejectPromise(err);
          },
        );
      });

    try {
      const { url: validatedUrl, guard } = await raceWithDeadline(
        this.validateTargetUrl(input.botId, input.rawUrl, input.event),
      );
      input.beforeSend?.(validatedUrl);
      const elapsed = Date.now() - startedAt;
      const remainingTimeoutMs = Math.max(1, input.timeoutMs - elapsed);
      return await this.sendWithGuard({
        validatedUrl,
        guard,
        method: input.method,
        headers: input.headers,
        body: input.body,
        credentials: input.credentials,
        maxResponseBytes: input.maxResponseBytes,
        timeoutMs: remainingTimeoutMs,
        event: input.event,
        signal: controller.signal,
      });
    } catch (err) {
      if (err instanceof McpFileBridgeError) {
        throw err;
      }
      const msg = err instanceof Error ? err.message : "";
      const errCode =
        msg === "redirect_blocked"
          ? "redirect_blocked"
          : msg === "size_limit_exceeded"
            ? "size_limit_exceeded"
            : msg === "upstream_http_error"
              ? "upstream_http_error"
              : msg === "transfer_timeout" || timedOut
                ? "transfer_timeout"
                : msg === "transfer_aborted"
                  ? "transfer_aborted"
                  : "upstream_error";
      throw new McpFileBridgeError(errCode, input.event, input.rawUrl);
    } finally {
      clearTimeout(deadlineTimer);
      unlinkAbort();
    }
  }

  private async sendWithGuard(input: {
    readonly validatedUrl: URL;
    readonly guard: SafeEgressGuard;
    readonly method: string;
    readonly headers: Record<string, string>;
    readonly body?: Uint8Array;
    readonly credentials: "omit" | "include";
    readonly maxResponseBytes: number;
    readonly timeoutMs: number;
    readonly event: string;
    readonly signal?: AbortSignal;
  }): Promise<{ readonly status: number; readonly body: Buffer }> {
    if (!this.customFetchFn) {
      return executePinnedHttpsTransfer({
        url: input.validatedUrl,
        guard: input.guard,
        method: input.method,
        headers: input.headers,
        body: input.body,
        maxResponseBytes: input.maxResponseBytes,
        timeoutMs: input.timeoutMs,
        signal: input.signal,
      });
    }

    const controller = new AbortController();
    const unlinkAbort = linkAbortSignal(input.signal, controller);
    const deadlineTimer = setTimeout(() => {
      controller.abort(new Error("transfer_timeout"));
    }, input.timeoutMs);
    deadlineTimer.unref?.();

    try {
      const response = await this.customFetchFn(input.validatedUrl.toString(), {
        method: input.method,
        headers: input.headers,
        body: input.body,
        redirect: "manual",
        credentials: input.credentials,
        signal: controller.signal,
        egressGuard: input.guard,
      });
      if (response.status >= 300 && response.status < 400) {
        await response.body?.cancel().catch(() => undefined);
        throw new McpFileBridgeError(
          "redirect_blocked",
          input.event,
          input.validatedUrl.toString(),
        );
      }
      if (response.status < 200 || response.status >= 300) {
        await response.body?.cancel().catch(() => undefined);
        throw new McpFileBridgeError(
          "upstream_http_error",
          input.event,
          input.validatedUrl.toString(),
        );
      }
      const body = await readResponseBounded(
        response,
        input.maxResponseBytes,
        input.validatedUrl.toString(),
        input.event,
      );
      return { status: response.status, body };
    } finally {
      clearTimeout(deadlineTimer);
      unlinkAbort();
    }
  }

  async uploadRequiredFiles(input: {
    readonly botId: string;
    readonly serverId?: string;
    readonly wire: McpFileUploadRequiredWire;
    readonly payloadsByField: Readonly<Record<string, Buffer>>;
    readonly connectorOrigin?: string;
    readonly localMaxBytes?: number;
    readonly timeoutMs?: number;
    readonly extraHeaders?: Readonly<Record<string, string>>;
    readonly mcpClient?: Pick<OutboundMcpClient, "callTool">;
    readonly originalCall?: {
      readonly serverId: string;
      readonly toolName: string;
      readonly arguments: Readonly<Record<string, unknown>>;
      readonly taskMeta?: Readonly<Record<string, unknown>>;
    };
    readonly signal?: AbortSignal;
  }): Promise<FileUploadExecutionResult> {
    this.assertNotEstopped("file_upload");
    assertAllowedFileHeaders(input.extraHeaders);

    const localMaxBytes = Math.max(
      1,
      Math.min(input.localMaxBytes ?? this.defaultMaxBytes, DEFAULT_MAX_FILE_TRANSFER_BYTES),
    );
    const timeoutMs = Math.max(25, input.timeoutMs ?? this.transferTimeoutMs);
    const connectorOrigin =
      input.connectorOrigin ??
      this.resolveConnectorOrigin?.(input.botId, input.serverId ?? input.originalCall?.serverId);

    const uploaded: Array<{ field: string; sha256: string; bytes: number; status: number }> = [];
    const totalUploads = input.wire.uploads.length;

    for (const spec of input.wire.uploads) {
      this.assertNotEstopped("file_upload", spec.url);
      const data = input.payloadsByField[spec.field];
      if (!data) {
        throw new McpFileBridgeError("missing_upload_payload", "file_upload", spec.url);
      }
      const effectiveMaxBytes =
        spec.maxBytes !== undefined ? Math.min(localMaxBytes, spec.maxBytes) : localMaxBytes;
      if (data.length > effectiveMaxBytes) {
        throw new McpFileBridgeError("size_limit_exceeded", "file_upload", spec.url, data.length);
      }

      const sha256 = createHash("sha256").update(data).digest("hex");
      let transferRes: { readonly status: number; readonly body: Buffer };
      try {
        transferRes = await this.runBoundedUrlTransfer({
          botId: input.botId,
          rawUrl: spec.url,
          method: spec.method,
          headers: { ...(input.extraHeaders ?? {}) },
          body: new Uint8Array(data),
          credentials: spec.credentials,
          maxResponseBytes: Math.min(1024 * 1024, localMaxBytes),
          timeoutMs,
          event: "file_upload",
          signal: input.signal,
          beforeSend: (validatedUrl) => {
            assertUploadCredentialsAllowed({
              credentials: spec.credentials,
              targetUrl: validatedUrl,
              connectorOrigin,
              byteLength: data.length,
              totalUploadsInBatch: totalUploads,
            });
          },
        });
      } catch (err) {
        if (err instanceof McpFileBridgeError) {
          this.emitTrace(err.redactedLog);
          throw err;
        }
        const errCode =
          err instanceof Error && err.message === "redirect_blocked"
            ? "redirect_blocked"
            : err instanceof Error && err.message === "size_limit_exceeded"
              ? "size_limit_exceeded"
              : "upstream_error";
        const bridgeErr = new McpFileBridgeError(errCode, "file_upload", spec.url, data.length);
        this.emitTrace(bridgeErr.redactedLog);
        throw bridgeErr;
      }

      if (transferRes.status >= 300 && transferRes.status < 400) {
        const err = new McpFileBridgeError(
          "redirect_blocked",
          "file_upload",
          spec.url,
          data.length,
        );
        this.emitTrace(err.redactedLog);
        throw err;
      }
      if (transferRes.status < 200 || transferRes.status >= 300) {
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
        status: transferRes.status,
      });
    }

    if (input.originalCall) {
      const client = input.mcpClient ?? this.mcpClient;
      if (!client) {
        throw new McpFileBridgeError("mcp_client_unavailable", "file_upload_resume");
      }
      const resumed = await client.callTool({
        serverId: input.originalCall.serverId,
        toolName: input.originalCall.toolName,
        arguments: input.originalCall.arguments,
        requestState: input.wire.requestState,
        taskMeta: input.originalCall.taskMeta,
        signal: input.signal,
      });
      return { uploaded, resumed };
    }

    return { uploaded };
  }

  async downloadFile(input: {
    readonly botId: string;
    readonly ref: McpFileDownloadRefWire;
    readonly maxBytes?: number;
    readonly timeoutMs?: number;
    readonly allowedRoots?: readonly string[];
    readonly isPathAllowed?: (botId: string, canonicalPath: string) => boolean;
    readonly extraHeaders?: Readonly<Record<string, string>>;
    readonly signal?: AbortSignal;
  }): Promise<FileDownloadExecutionResult> {
    const maxBytes = Math.max(
      1,
      Math.min(input.maxBytes ?? this.defaultMaxBytes, DEFAULT_MAX_FILE_TRANSFER_BYTES),
    );
    const timeoutMs = Math.max(25, input.timeoutMs ?? this.transferTimeoutMs);
    this.assertNotEstopped("file_download", input.ref.url);

    let fullBytes: Buffer;
    const eventName = input.ref.url ? "file_download" : "file_download_path";

    if (input.ref.url) {
      assertAllowedFileHeaders(input.extraHeaders);

      let transferRes: { readonly status: number; readonly body: Buffer };
      try {
        transferRes = await this.runBoundedUrlTransfer({
          botId: input.botId,
          rawUrl: input.ref.url,
          method: "GET",
          headers: { ...(input.extraHeaders ?? {}) },
          credentials: "omit",
          maxResponseBytes: maxBytes,
          timeoutMs,
          event: "file_download",
          signal: input.signal,
        });
      } catch (err) {
        if (err instanceof McpFileBridgeError) {
          this.emitTrace(err.redactedLog);
          throw err;
        }
        const errCode =
          err instanceof Error && err.message === "redirect_blocked"
            ? "redirect_blocked"
            : err instanceof Error && err.message === "size_limit_exceeded"
              ? "size_limit_exceeded"
              : "upstream_error";
        const bridgeErr = new McpFileBridgeError(errCode, "file_download", input.ref.url);
        this.emitTrace(bridgeErr.redactedLog);
        throw bridgeErr;
      }

      if (transferRes.status >= 300 && transferRes.status < 400) {
        const err = new McpFileBridgeError("redirect_blocked", "file_download", input.ref.url);
        this.emitTrace(err.redactedLog);
        throw err;
      }
      if (transferRes.status < 200 || transferRes.status >= 300) {
        const err = new McpFileBridgeError("upstream_http_error", "file_download", input.ref.url);
        this.emitTrace(err.redactedLog);
        throw err;
      }
      fullBytes = transferRes.body;
    } else if (input.ref.path) {
      const roots =
        input.allowedRoots ??
        this.resolveAllowedDownloadRoots?.(input.botId) ??
        this.allowedDownloadRoots;
      const canonicalPath = assertSafeVerifiedFileInRoots(input.ref.path, roots);
      const gate = input.isPathAllowed ?? this.isPathDownloadAllowed;
      if (gate && !gate(input.botId, canonicalPath)) {
        throw new McpFileBridgeError("path_download_denied", "file_download_path");
      }
      fullBytes = readLocalFileBounded(canonicalPath, maxBytes);
    } else {
      throw new McpFileBridgeError("download_source_missing", "file_download");
    }

    const totalBytes = fullBytes.length;
    if (input.ref.size !== undefined && totalBytes !== input.ref.size) {
      const err = new McpFileBridgeError("size_mismatch", eventName, input.ref.url, totalBytes);
      this.emitTrace(err.redactedLog);
      throw err;
    }

    const digest = createHash("sha256").update(fullBytes).digest("hex");
    if (input.ref.sha256 !== undefined && digest !== input.ref.sha256.toLowerCase()) {
      const err = new McpFileBridgeError("sha256_mismatch", eventName, input.ref.url, totalBytes);
      this.emitTrace(err.redactedLog);
      throw err;
    }

    const stored = storeDeliverableArtifact(
      this.vault,
      `mcpfile:${input.botId}:${digest}`,
      fullBytes.toString("base64"),
    );
    let finalVaultRef = stored.vaultRef;
    let finalSha = digest;
    const maybePut = this.vault as {
      put?: (a: unknown, b?: unknown) => { readonly vaultRef: string; readonly sha256: string };
    };
    if (typeof maybePut.put === "function") {
      if (maybePut.put.length <= 1) {
        const putRes = maybePut.put(fullBytes);
        finalVaultRef = putRes.vaultRef;
        finalSha = putRes.sha256;
      } else {
        const putRes = maybePut.put(`vault://mcp-files/${input.botId}/${digest}`, fullBytes);
        finalVaultRef = putRes.vaultRef;
        finalSha = putRes.sha256;
      }
    }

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
      vaultRef: finalVaultRef,
      sha256: finalSha,
      size: totalBytes,
      ...(input.ref.mimeType ? { mimeType: input.ref.mimeType } : {}),
    };
  }
}
