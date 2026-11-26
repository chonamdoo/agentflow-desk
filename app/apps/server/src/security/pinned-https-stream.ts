import { createHash, randomUUID } from "node:crypto";
import { createWriteStream, mkdirSync, rmSync } from "node:fs";
import {
  type ClientRequest,
  request as httpRequest,
  type IncomingHttpHeaders,
  type IncomingMessage,
} from "node:http";
import { request as httpsRequest } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import {
  assertVitestNetworkGuardrail,
  computeEndpointTargetRef,
  HttpEndpointGateError,
  type HttpEndpointGateOptions,
  type ValidatedHttpEndpoint,
  validateHttpEndpoint,
} from "./http-endpoint-gate";
import type { SsrfPolicyOptions } from "./ssrf-policy";

export const DEFAULT_JSON_MAX_BYTES = 64 * 1024;
export const DEFAULT_MEDIA_MAX_BYTES = 268_435_456;
export const DEFAULT_STREAM_TIMEOUT_MS = 60_000;

export interface PinnedTransportRequest {
  readonly url: URL;
  readonly method: string;
  readonly headers: Readonly<Record<string, string>>;
  readonly body?: Buffer | Uint8Array | string;
  readonly lookup: ValidatedHttpEndpoint["lookup"];
  readonly agent: false;
  readonly servername?: string;
}

export interface PinnedTransportHandle {
  readonly response: Promise<IncomingMessage>;
  readonly destroy: () => void;
}

export type PinnedHttpTransport = (req: PinnedTransportRequest) => PinnedTransportHandle;

export interface PinnedHttpsStreamOptions {
  readonly method?: string;
  readonly headers?: Readonly<Record<string, string>>;
  readonly authorization?: string;
  readonly apiHost?: string;
  readonly allowedHosts?: readonly string[] | ReadonlySet<string>;
  readonly allowLoopback?: boolean;
  readonly body?: Buffer | Uint8Array | string;
  readonly maxJsonBytes?: number;
  readonly maxBytes?: number;
  readonly timeoutMs?: number;
  readonly headerTimeoutMs?: number;
  readonly signal?: AbortSignal;
  readonly tmpDir?: string;
  readonly knownSecrets?: readonly (string | Buffer)[];
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
}

export type PinnedHttpsRequestOptions = PinnedHttpsStreamOptions;

export interface DownloadExternalOptions {
  readonly apiHost?: string;
  readonly allowedHosts?: readonly string[] | ReadonlySet<string>;
  readonly allowLoopback?: boolean;
  readonly headers?: Readonly<Record<string, string>>;
  readonly authorization?: string;
  readonly maxJsonBytes?: number;
  readonly maxBytes?: number;
  readonly timeoutMs?: number;
  readonly headerTimeoutMs?: number;
  readonly signal?: AbortSignal;
  readonly tmpDir?: string;
  readonly knownSecrets?: readonly (string | Buffer)[];
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
}

export interface PinnedJsonResponse {
  readonly kind: "json";
  readonly status: number;
  readonly headers: Readonly<Record<string, string>>;
  readonly body: unknown;
}

export interface PinnedFileResponse {
  readonly kind: "file";
  readonly status: number;
  readonly headers: Readonly<Record<string, string>>;
  readonly contentType: string;
  readonly tmpPath: string;
  readonly bytes: number;
  readonly sha256: string;
}

export type PinnedHttpsStreamResult = PinnedJsonResponse | PinnedFileResponse;

function normalizeHeaders(rawHeaders: IncomingHttpHeaders): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(rawHeaders)) {
    if (typeof value === "string") {
      out[key.toLowerCase()] = value;
    } else if (Array.isArray(value)) {
      out[key.toLowerCase()] = value.join(", ");
    }
  }
  return out;
}

function parseContentTypeMime(rawHeader: string | undefined): string {
  if (!rawHeader) return "application/octet-stream";
  const semiIdx = rawHeader.indexOf(";");
  const mime = (semiIdx >= 0 ? rawHeader.slice(0, semiIdx) : rawHeader).trim().toLowerCase();
  return mime.length > 0 ? mime : "application/octet-stream";
}

function isJsonContentType(mime: string): boolean {
  return mime === "application/json" || mime.endsWith("+json");
}

function parseContentLength(rawHeader: string | undefined): number | null {
  if (rawHeader === undefined) return null;
  const trimmed = rawHeader.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const parsed = Number.parseInt(trimmed, 10);
  return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : null;
}

function removeTempFileBestEffort(filePath: string | null): void {
  if (!filePath) return;
  try {
    rmSync(filePath, { force: true });
  } catch (err) {
    const code =
      typeof err === "object" && err !== null && "code" in err
        ? String((err as { code?: unknown }).code)
        : "unknown";
    if (code !== "ENOENT") {
      process.stderr.write(`pinned-https-stream: temp cleanup error (${code})\n`);
    }
  }
}

function createNodePinnedTransport(): PinnedHttpTransport {
  return (reqInput: PinnedTransportRequest): PinnedTransportHandle => {
    let clientReq: ClientRequest | null = null;
    const response = new Promise<IncomingMessage>((resolvePromise, rejectPromise) => {
      const requestOptions = {
        method: reqInput.method,
        headers: { ...reqInput.headers },
        lookup: reqInput.lookup,
        agent: false as const,
      };
      const req =
        reqInput.url.protocol === "https:"
          ? httpsRequest(
              reqInput.url,
              {
                ...requestOptions,
                ...(reqInput.servername ? { servername: reqInput.servername } : {}),
              },
              (res) => resolvePromise(res),
            )
          : httpRequest(reqInput.url, requestOptions, (res) => resolvePromise(res));
      clientReq = req;
      req.on("error", (err) => rejectPromise(err));
      if (reqInput.body !== undefined) {
        req.write(reqInput.body);
      }
      req.end();
    });
    return {
      response,
      destroy: () => {
        clientReq?.destroy();
      },
    };
  };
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

function readBoundedStreamToBuffer(input: {
  readonly stream: IncomingMessage;
  readonly maxBytes: number;
  readonly overflowCode: "json_size_limit_exceeded" | "size_limit_exceeded";
  readonly targetRef: string;
  readonly signal: AbortSignal;
  readonly isTimedOut: () => boolean;
  readonly destroyRequest: () => void;
}): Promise<Buffer> {
  return new Promise<Buffer>((resolvePromise, rejectPromise) => {
    let settled = false;
    const chunks: Buffer[] = [];
    let totalBytes = 0;

    const cleanup = () => {
      input.signal.removeEventListener("abort", onAbort);
    };
    const finishResolve = (buf: Buffer) => {
      if (settled) return;
      settled = true;
      cleanup();
      resolvePromise(buf);
    };
    const finishReject = (err: HttpEndpointGateError) => {
      if (settled) return;
      settled = true;
      cleanup();
      input.stream.destroy();
      input.destroyRequest();
      rejectPromise(err);
    };
    const onAbort = () => {
      const code = input.isTimedOut() ? "transfer_timeout" : "transfer_aborted";
      finishReject(new HttpEndpointGateError(code, "aborted", input.targetRef));
    };

    if (input.signal.aborted) {
      onAbort();
      return;
    }
    input.signal.addEventListener("abort", onAbort, { once: true });

    input.stream.on("data", (rawChunk: Buffer | string) => {
      if (settled) return;
      const chunk = Buffer.isBuffer(rawChunk) ? rawChunk : Buffer.from(rawChunk, "utf8");
      totalBytes += chunk.length;
      if (totalBytes > input.maxBytes) {
        finishReject(new HttpEndpointGateError(input.overflowCode, "limit", input.targetRef));
        return;
      }
      chunks.push(chunk);
    });

    input.stream.on("error", () => {
      if (settled) return;
      if (input.signal.aborted) {
        onAbort();
        return;
      }
      finishReject(new HttpEndpointGateError("upstream_error", "network", input.targetRef));
    });

    input.stream.on("end", () => {
      finishResolve(Buffer.concat(chunks));
    });

    input.stream.on("close", () => {
      if (settled) return;
      if (input.signal.aborted) {
        onAbort();
        return;
      }
      if (!input.stream.complete) {
        finishReject(new HttpEndpointGateError("upstream_error", "network", input.targetRef));
      }
    });
  });
}

async function streamResponseToTempFile(input: {
  readonly stream: IncomingMessage;
  readonly maxBytes: number;
  readonly targetRef: string;
  readonly tmpDir: string;
  readonly signal: AbortSignal;
  readonly isTimedOut: () => boolean;
  readonly destroyRequest: () => void;
}): Promise<{ readonly tmpPath: string; readonly bytes: number; readonly sha256: string }> {
  mkdirSync(input.tmpDir, { recursive: true });
  const tmpPath = join(input.tmpDir, `af-stream-${randomUUID()}.tmp`);
  const hash = createHash("sha256");
  let totalBytes = 0;

  const counterTransform = new Transform({
    transform(chunk: Buffer | string, _encoding, callback) {
      const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk, "utf8");
      totalBytes += buf.length;
      if (totalBytes > input.maxBytes) {
        callback(
          new HttpEndpointGateError("size_limit_exceeded", "limit", input.targetRef, {
            message: "Streaming response exceeded maximum byte limit",
          }),
        );
        return;
      }
      hash.update(buf);
      callback(null, buf);
    },
  });

  const writeStream = createWriteStream(tmpPath, { flags: "wx", mode: 0o600 });

  const onAbort = () => {
    input.stream.destroy();
    input.destroyRequest();
    writeStream.destroy();
  };
  if (input.signal.aborted) {
    onAbort();
    removeTempFileBestEffort(tmpPath);
    const code = input.isTimedOut() ? "transfer_timeout" : "transfer_aborted";
    throw new HttpEndpointGateError(code, "aborted", input.targetRef);
  }
  input.signal.addEventListener("abort", onAbort, { once: true });

  try {
    await pipeline(input.stream, counterTransform, writeStream);
    return {
      tmpPath,
      bytes: totalBytes,
      sha256: hash.digest("hex"),
    };
  } catch (err) {
    input.stream.destroy();
    input.destroyRequest();
    writeStream.destroy();
    removeTempFileBestEffort(tmpPath);
    if (err instanceof HttpEndpointGateError) {
      throw err;
    }
    if (input.signal.aborted) {
      const code = input.isTimedOut() ? "transfer_timeout" : "transfer_aborted";
      throw new HttpEndpointGateError(code, "aborted", input.targetRef);
    }
    throw new HttpEndpointGateError("upstream_error", "network", input.targetRef, {
      message: "Upstream binary stream failed",
    });
  } finally {
    input.signal.removeEventListener("abort", onAbort);
  }
}

async function raceWithAbort<T>(
  promise: Promise<T>,
  signal: AbortSignal,
  isTimedOut: () => boolean,
  targetRef: string,
): Promise<T> {
  if (signal.aborted) {
    promise.catch(() => undefined);
    throw new HttpEndpointGateError(
      isTimedOut() ? "transfer_timeout" : "transfer_aborted",
      "aborted",
      targetRef,
    );
  }
  return await new Promise<T>((resolvePromise, rejectPromise) => {
    let settled = false;
    const onAbort = () => {
      if (settled) return;
      settled = true;
      rejectPromise(
        new HttpEndpointGateError(
          isTimedOut() ? "transfer_timeout" : "transfer_aborted",
          "aborted",
          targetRef,
        ),
      );
    };
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        signal.removeEventListener("abort", onAbort);
        resolvePromise(value);
      },
      (err: unknown) => {
        if (settled) return;
        settled = true;
        signal.removeEventListener("abort", onAbort);
        rejectPromise(err);
      },
    );
  });
}

function normalizePositiveTimeoutMs(raw: number | undefined, fallback: number): number {
  if (raw === undefined) return fallback;
  if (!Number.isFinite(raw) || raw < 1) {
    return 1;
  }
  return Math.floor(raw);
}

async function executeValidatedStream(
  validated: ValidatedHttpEndpoint,
  opts: {
    readonly method: string;
    readonly body?: Buffer | Uint8Array | string;
    readonly maxJsonBytes: number;
    readonly maxBytes: number;
    readonly deadlineAt: number;
    readonly controller: AbortController;
    readonly isTimedOut: () => boolean;
    readonly markTimedOut: () => void;
    readonly clearHeaderTimer?: () => void;
    readonly tmpDir: string;
    readonly transport?: PinnedHttpTransport;
  },
): Promise<PinnedHttpsStreamResult> {
  assertVitestNetworkGuardrail({
    kind: validated.kind,
    hasMockTransport: Boolean(opts.transport),
    targetRef: validated.targetRef,
  });

  const { controller, isTimedOut } = opts;
  const transport = opts.transport ?? createNodePinnedTransport();
  let handle: PinnedTransportHandle | null = null;
  const onControllerAbort = () => {
    handle?.destroy();
  };
  controller.signal.addEventListener("abort", onControllerAbort, { once: true });

  try {
    if (controller.signal.aborted) {
      throw new HttpEndpointGateError(
        isTimedOut() ? "transfer_timeout" : "transfer_aborted",
        "aborted",
        validated.targetRef,
      );
    }
    const remainingMs = opts.deadlineAt - Date.now();
    if (remainingMs <= 0) {
      opts.markTimedOut();
      controller.abort();
      throw new HttpEndpointGateError("transfer_timeout", "aborted", validated.targetRef);
    }

    handle = transport({
      url: validated.url,
      method: opts.method,
      headers: validated.headers,
      body: opts.body,
      lookup: validated.lookup,
      agent: false,
      ...(validated.url.protocol === "https:" ? { servername: validated.url.hostname } : {}),
    });

    const response = await new Promise<IncomingMessage>((resolvePromise, rejectPromise) => {
      if (!handle) {
        rejectPromise(new HttpEndpointGateError("upstream_error", "network", validated.targetRef));
        return;
      }
      const onWaitAbort = () => {
        handle?.destroy();
        rejectPromise(
          new HttpEndpointGateError(
            isTimedOut() ? "transfer_timeout" : "transfer_aborted",
            "aborted",
            validated.targetRef,
          ),
        );
      };
      if (controller.signal.aborted) {
        onWaitAbort();
        return;
      }
      controller.signal.addEventListener("abort", onWaitAbort, { once: true });
      handle.response.then(
        (res) => {
          controller.signal.removeEventListener("abort", onWaitAbort);
          resolvePromise(res);
        },
        (err) => {
          controller.signal.removeEventListener("abort", onWaitAbort);
          if (err instanceof HttpEndpointGateError) {
            rejectPromise(err);
            return;
          }
          if (controller.signal.aborted) {
            rejectPromise(
              new HttpEndpointGateError(
                isTimedOut() ? "transfer_timeout" : "transfer_aborted",
                "aborted",
                validated.targetRef,
              ),
            );
            return;
          }
          rejectPromise(
            new HttpEndpointGateError("upstream_error", "network", validated.targetRef, {
              message: "Upstream network request failed",
            }),
          );
        },
      );
    });

    const status = response.statusCode ?? 0;
    const headers = normalizeHeaders(response.headers);

    if (status >= 300 && status < 400) {
      response.destroy();
      handle.destroy();
      throw new HttpEndpointGateError("redirect_blocked", "redirect", validated.targetRef, {
        message: "HTTP redirects are strictly rejected",
        upstreamStatus: status,
      });
    }

    if (status < 200 || status >= 300) {
      response.destroy();
      handle.destroy();
      throw new HttpEndpointGateError(
        "upstream_http_error",
        status >= 500 ? "server" : "client",
        validated.targetRef,
        {
          message: `Upstream HTTP error ${status}`,
          upstreamStatus: status,
        },
      );
    }

    const contentType = parseContentTypeMime(headers["content-type"]);
    const contentLength = parseContentLength(headers["content-length"]);

    if (isJsonContentType(contentType)) {
      if (contentLength !== null && contentLength > opts.maxJsonBytes) {
        response.destroy();
        handle.destroy();
        throw new HttpEndpointGateError("json_size_limit_exceeded", "limit", validated.targetRef, {
          message: "JSON response exceeds maximum allowed size",
        });
      }
      const jsonBuf = await readBoundedStreamToBuffer({
        stream: response,
        maxBytes: opts.maxJsonBytes,
        overflowCode: "json_size_limit_exceeded",
        targetRef: validated.targetRef,
        signal: controller.signal,
        isTimedOut,
        destroyRequest: () => handle?.destroy(),
      });
      let parsedBody: unknown;
      try {
        parsedBody = JSON.parse(jsonBuf.toString("utf8"));
      } catch {
        throw new HttpEndpointGateError("invalid_json", "server", validated.targetRef, {
          message: "Upstream returned malformed JSON response",
        });
      }
      return {
        kind: "json",
        status,
        headers,
        body: parsedBody,
      };
    }

    if (contentLength !== null && contentLength > opts.maxBytes) {
      response.destroy();
      handle.destroy();
      throw new HttpEndpointGateError("size_limit_exceeded", "limit", validated.targetRef, {
        message: "Binary response exceeds maximum allowed size",
      });
    }

    opts.clearHeaderTimer?.();

    const streamed = await streamResponseToTempFile({
      stream: response,
      maxBytes: opts.maxBytes,
      targetRef: validated.targetRef,
      tmpDir: opts.tmpDir,
      signal: controller.signal,
      isTimedOut,
      destroyRequest: () => handle?.destroy(),
    });

    return {
      kind: "file",
      status,
      headers,
      contentType,
      tmpPath: streamed.tmpPath,
      bytes: streamed.bytes,
      sha256: streamed.sha256,
    };
  } finally {
    controller.signal.removeEventListener("abort", onControllerAbort);
  }
}

async function runPinnedRequest(
  rawUrl: string,
  gateOpts: HttpEndpointGateOptions,
  streamOpts: {
    readonly method: string;
    readonly body?: Buffer | Uint8Array | string;
    readonly maxJsonBytes: number;
    readonly maxBytes: number;
    readonly timeoutMs: number;
    readonly headerTimeoutMs?: number;
    readonly signal?: AbortSignal;
    readonly tmpDir: string;
    readonly transport?: PinnedHttpTransport;
  },
): Promise<PinnedHttpsStreamResult> {
  const targetRef = computeEndpointTargetRef(typeof rawUrl === "string" ? rawUrl.trim() : "") ?? "";
  const deadlineAt = Date.now() + streamOpts.timeoutMs;
  const controller = new AbortController();
  const unlinkAbort = linkAbortSignal(streamOpts.signal, controller);
  let timedOut = false;
  const deadlineTimer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, streamOpts.timeoutMs);
  deadlineTimer.unref?.();

  let headerTimer: ReturnType<typeof setTimeout> | null = null;
  if (streamOpts.headerTimeoutMs !== undefined) {
    const effectiveHeaderTimeoutMs = Math.min(streamOpts.headerTimeoutMs, streamOpts.timeoutMs);
    headerTimer = setTimeout(() => {
      timedOut = true;
      controller.abort();
    }, effectiveHeaderTimeoutMs);
    headerTimer.unref?.();
  }
  const clearHeaderTimer = () => {
    if (headerTimer !== null) {
      clearTimeout(headerTimer);
      headerTimer = null;
    }
  };

  try {
    const validated = await raceWithAbort(
      validateHttpEndpoint(rawUrl, gateOpts),
      controller.signal,
      () => timedOut,
      targetRef,
    );
    return await executeValidatedStream(validated, {
      method: streamOpts.method,
      body: streamOpts.body,
      maxJsonBytes: streamOpts.maxJsonBytes,
      maxBytes: streamOpts.maxBytes,
      deadlineAt,
      controller,
      isTimedOut: () => timedOut,
      markTimedOut: () => {
        timedOut = true;
      },
      clearHeaderTimer,
      tmpDir: streamOpts.tmpDir,
      transport: streamOpts.transport,
    });
  } finally {
    clearHeaderTimer();
    clearTimeout(deadlineTimer);
    unlinkAbort();
  }
}

export async function pinnedHttpsRequest(
  rawUrl: string,
  opts: PinnedHttpsStreamOptions = {},
): Promise<PinnedHttpsStreamResult> {
  const gateOpts: HttpEndpointGateOptions = {
    mode: "api",
    allowedHosts: opts.allowedHosts,
    allowLoopback: opts.allowLoopback,
    apiHost: opts.apiHost,
    headers: opts.headers,
    authorization: opts.authorization,
    ssrfOptions: opts.ssrfOptions,
    hasMockTransport: Boolean(opts.transport),
  };
  return runPinnedRequest(rawUrl, gateOpts, {
    method: (opts.method ?? "GET").trim().toUpperCase(),
    body: opts.body,
    maxJsonBytes: Math.max(1, opts.maxJsonBytes ?? DEFAULT_JSON_MAX_BYTES),
    maxBytes: Math.max(1, opts.maxBytes ?? DEFAULT_MEDIA_MAX_BYTES),
    timeoutMs: normalizePositiveTimeoutMs(opts.timeoutMs, DEFAULT_STREAM_TIMEOUT_MS),
    ...(opts.headerTimeoutMs !== undefined
      ? {
          headerTimeoutMs: normalizePositiveTimeoutMs(
            opts.headerTimeoutMs,
            DEFAULT_STREAM_TIMEOUT_MS,
          ),
        }
      : {}),
    signal: opts.signal,
    tmpDir: opts.tmpDir ?? tmpdir(),
    transport: opts.transport,
  });
}

export async function downloadExternal(
  rawUrl: string,
  opts: DownloadExternalOptions = {},
): Promise<PinnedHttpsStreamResult> {
  const gateOpts: HttpEndpointGateOptions = {
    mode: "external_download",
    allowedHosts: opts.allowedHosts,
    allowLoopback: opts.allowLoopback ?? false,
    apiHost: opts.apiHost,
    headers: opts.headers,
    authorization: opts.authorization,
    ssrfOptions: opts.ssrfOptions,
    hasMockTransport: Boolean(opts.transport),
  };
  return runPinnedRequest(rawUrl, gateOpts, {
    method: "GET",
    maxJsonBytes: Math.max(1, opts.maxJsonBytes ?? DEFAULT_JSON_MAX_BYTES),
    maxBytes: Math.max(1, opts.maxBytes ?? DEFAULT_MEDIA_MAX_BYTES),
    timeoutMs: normalizePositiveTimeoutMs(opts.timeoutMs, DEFAULT_STREAM_TIMEOUT_MS),
    ...(opts.headerTimeoutMs !== undefined
      ? {
          headerTimeoutMs: normalizePositiveTimeoutMs(
            opts.headerTimeoutMs,
            DEFAULT_STREAM_TIMEOUT_MS,
          ),
        }
      : {}),
    signal: opts.signal,
    tmpDir: opts.tmpDir ?? tmpdir(),
    transport: opts.transport,
  });
}
