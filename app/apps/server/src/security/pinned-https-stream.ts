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
  HttpEndpointGateError,
  type HttpEndpointGateOptions,
  scrubUpstreamErrorText,
  type ValidatedHttpEndpoint,
  validateHttpEndpoint,
} from "./http-endpoint-gate";
import type { SsrfPolicyOptions } from "./ssrf-policy";

export const DEFAULT_JSON_MAX_BYTES = 64 * 1024;
export const DEFAULT_MEDIA_MAX_BYTES = 268_435_456;
export const DEFAULT_STREAM_TIMEOUT_MS = 60_000;
const MAX_ERROR_BODY_SCAN_BYTES = 8 * 1024;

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
  readonly signal?: AbortSignal;
  readonly tmpDir?: string;
  readonly knownSecrets?: readonly (string | Buffer)[];
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
}

export interface DownloadExternalOptions {
  readonly apiHost?: string;
  readonly allowedHosts?: readonly string[] | ReadonlySet<string>;
  readonly allowLoopback?: boolean;
  readonly headers?: Readonly<Record<string, string>>;
  readonly authorization?: string;
  readonly maxJsonBytes?: number;
  readonly maxBytes?: number;
  readonly timeoutMs?: number;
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
  readonly overflowCode: "json_size_limit_exceeded" | "size_limit_exceeded" | null;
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
        if (input.overflowCode !== null) {
          finishReject(new HttpEndpointGateError(input.overflowCode, "limit", input.targetRef));
          return;
        }
        const remaining = input.maxBytes - (totalBytes - chunk.length);
        if (remaining > 0) {
          chunks.push(chunk.subarray(0, remaining));
        }
        input.stream.destroy();
        input.destroyRequest();
        finishResolve(Buffer.concat(chunks));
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

async function executeValidatedStream(
  validated: ValidatedHttpEndpoint,
  opts: {
    readonly method: string;
    readonly body?: Buffer | Uint8Array | string;
    readonly maxJsonBytes: number;
    readonly maxBytes: number;
    readonly timeoutMs: number;
    readonly signal?: AbortSignal;
    readonly tmpDir: string;
    readonly knownSecrets: readonly (string | Buffer)[];
    readonly transport?: PinnedHttpTransport;
  },
): Promise<PinnedHttpsStreamResult> {
  assertVitestNetworkGuardrail({
    kind: validated.kind,
    hasMockTransport: Boolean(opts.transport),
    targetRef: validated.targetRef,
  });

  const controller = new AbortController();
  const unlinkAbort = linkAbortSignal(opts.signal, controller);
  let timedOut = false;
  const deadlineTimer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, opts.timeoutMs);
  deadlineTimer.unref?.();

  const transport = opts.transport ?? createNodePinnedTransport();
  let handle: PinnedTransportHandle | null = null;
  const onControllerAbort = () => {
    handle?.destroy();
  };
  controller.signal.addEventListener("abort", onControllerAbort, { once: true });

  try {
    if (controller.signal.aborted) {
      throw new HttpEndpointGateError(
        timedOut ? "transfer_timeout" : "transfer_aborted",
        "aborted",
        validated.targetRef,
      );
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
            timedOut ? "transfer_timeout" : "transfer_aborted",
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
                timedOut ? "transfer_timeout" : "transfer_aborted",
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
      const errorBodyBuf = await readBoundedStreamToBuffer({
        stream: response,
        maxBytes: MAX_ERROR_BODY_SCAN_BYTES,
        overflowCode: null,
        targetRef: validated.targetRef,
        signal: controller.signal,
        isTimedOut: () => timedOut,
        destroyRequest: () => handle?.destroy(),
      });
      const scrubbed = scrubUpstreamErrorText(errorBodyBuf.toString("utf8"), opts.knownSecrets);
      throw new HttpEndpointGateError(
        "upstream_http_error",
        status >= 500 ? "server" : "client",
        validated.targetRef,
        {
          message: `Upstream HTTP error (${status}): ${scrubbed}`,
          upstreamStatus: status,
          scrubbedDetail: scrubbed,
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
        isTimedOut: () => timedOut,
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

    const streamed = await streamResponseToTempFile({
      stream: response,
      maxBytes: opts.maxBytes,
      targetRef: validated.targetRef,
      tmpDir: opts.tmpDir,
      signal: controller.signal,
      isTimedOut: () => timedOut,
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
    clearTimeout(deadlineTimer);
    controller.signal.removeEventListener("abort", onControllerAbort);
    unlinkAbort();
  }
}

function collectSecretsForErrorScrub(
  knownSecrets: readonly (string | Buffer)[] | undefined,
  authorization: string | undefined,
  headers: Readonly<Record<string, string>> | undefined,
): readonly (string | Buffer)[] {
  const out: (string | Buffer)[] = [...(knownSecrets ?? [])];
  const addAuthValue = (val: string | undefined): void => {
    if (!val) return;
    const trimmed = val.trim();
    if (trimmed.length >= 4) out.push(trimmed);
    const spaceIdx = trimmed.indexOf(" ");
    if (spaceIdx > 0) {
      const tokenPart = trimmed.slice(spaceIdx + 1).trim();
      if (tokenPart.length >= 4) out.push(tokenPart);
    }
  };
  addAuthValue(authorization);
  if (headers) {
    for (const [k, v] of Object.entries(headers)) {
      if (k.trim().toLowerCase() === "authorization") {
        addAuthValue(v);
      }
    }
  }
  return out;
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
  const validated = await validateHttpEndpoint(rawUrl, gateOpts);
  return executeValidatedStream(validated, {
    method: (opts.method ?? "GET").trim().toUpperCase(),
    body: opts.body,
    maxJsonBytes: Math.max(1, opts.maxJsonBytes ?? DEFAULT_JSON_MAX_BYTES),
    maxBytes: Math.max(1, opts.maxBytes ?? DEFAULT_MEDIA_MAX_BYTES),
    timeoutMs: Math.max(25, opts.timeoutMs ?? DEFAULT_STREAM_TIMEOUT_MS),
    signal: opts.signal,
    tmpDir: opts.tmpDir ?? tmpdir(),
    knownSecrets: collectSecretsForErrorScrub(opts.knownSecrets, opts.authorization, opts.headers),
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
  const validated = await validateHttpEndpoint(rawUrl, gateOpts);
  return executeValidatedStream(validated, {
    method: "GET",
    maxJsonBytes: Math.max(1, opts.maxJsonBytes ?? DEFAULT_JSON_MAX_BYTES),
    maxBytes: Math.max(1, opts.maxBytes ?? DEFAULT_MEDIA_MAX_BYTES),
    timeoutMs: Math.max(25, opts.timeoutMs ?? DEFAULT_STREAM_TIMEOUT_MS),
    signal: opts.signal,
    tmpDir: opts.tmpDir ?? tmpdir(),
    knownSecrets: collectSecretsForErrorScrub(opts.knownSecrets, opts.authorization, opts.headers),
    transport: opts.transport,
  });
}
