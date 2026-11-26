import { createHash, randomUUID } from "node:crypto";
import { mkdirSync, rmSync } from "node:fs";
import { open, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  MEDIA_DOWNLOAD_MAX_BYTES,
  type MediaAdapterKind,
  ProviderAdapterIdSchema,
} from "@codeden/contracts/bots";
import { HttpEndpointGateError } from "../../security/http-endpoint-gate";
import {
  DEFAULT_JSON_MAX_BYTES,
  DEFAULT_STREAM_TIMEOUT_MS,
  type PinnedHttpsStreamResult,
  type PinnedHttpTransport,
  downloadExternal as pinnedDownloadExternal,
  pinnedHttpsRequest,
} from "../../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../../security/ssrf-policy";
import type { DiskArtifactVaultFileResult } from "../p45-wiring/adapters";
import { type Mp4ProbeResult, probeMp4 } from "./mp4-probe";

const DATA_URI_BASE64_RE = /^data:([a-z0-9.+-]+\/[a-z0-9.+-]+);base64,([A-Za-z0-9+/=\s]+)$/i;
const RAW_BASE64_RE = /^[A-Za-z0-9+/=\s]+$/;

export interface MediaVaultFileWriter {
  putFile(tmpPath: string, expectedSha256?: string): Promise<DiskArtifactVaultFileResult>;
}

export interface StoredMediaArtifact {
  readonly kind: MediaAdapterKind;
  readonly vaultRef: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly contentType: string;
  readonly probe?: Mp4ProbeResult;
  readonly width?: number;
  readonly height?: number;
}

export interface MediaArtifactSink {
  commitTempFile(input: {
    readonly kind: MediaAdapterKind;
    readonly tmpPath: string;
    readonly expectedSha256?: string;
    readonly contentType: string;
  }): Promise<StoredMediaArtifact>;
  commitBase64(input: {
    readonly kind: MediaAdapterKind;
    readonly base64: string;
    readonly contentType?: string;
  }): Promise<StoredMediaArtifact>;
}

export interface MediaAdapterHttpRequestOptions {
  readonly method?: "GET" | "POST" | "DELETE";
  readonly headers?: Readonly<Record<string, string>>;
  readonly body?: unknown;
  readonly timeoutMs?: number;
  readonly headerTimeoutMs?: number;
  readonly signal?: AbortSignal;
  readonly maxJsonBytes?: number;
  readonly maxBytes?: number;
}

export interface MediaAdapterHttpJsonResult {
  readonly status: number;
  readonly headers: Readonly<Record<string, string>>;
  readonly body: unknown;
}

export type MediaAdapterHttpStreamResult = PinnedHttpsStreamResult;

export interface MediaAdapterHttpClient {
  json(url: string, opts?: MediaAdapterHttpRequestOptions): Promise<MediaAdapterHttpJsonResult>;
  stream(url: string, opts?: MediaAdapterHttpRequestOptions): Promise<MediaAdapterHttpStreamResult>;
}

export class MediaSecretEchoError extends Error {
  readonly code = "secret_echoed_in_response" as const;

  constructor(fieldName: string) {
    super(`Provider echoed sensitive credential material in ${fieldName}`);
    this.name = "MediaSecretEchoError";
  }
}

export function assertMetadataFreeOfSecrets(
  value: string,
  knownSecrets: readonly (string | Buffer)[] | undefined,
  fieldName = "metadata",
): void {
  if (!knownSecrets || knownSecrets.length === 0 || value.length === 0) {
    return;
  }
  for (const rawSecret of knownSecrets) {
    const secret = Buffer.isBuffer(rawSecret) ? rawSecret.toString("utf8") : rawSecret;
    if (secret.length > 0 && value.includes(secret)) {
      throw new MediaSecretEchoError(fieldName);
    }
  }
}

export interface MediaAdapterContext {
  readonly http: MediaAdapterHttpClient;
  readonly downloadExternal: (
    url: string,
    sink: MediaArtifactSink,
    opts?: {
      readonly kind?: MediaAdapterKind;
      readonly timeoutMs?: number;
      readonly headerTimeoutMs?: number;
      readonly signal?: AbortSignal;
      readonly maxBytes?: number;
    },
  ) => Promise<StoredMediaArtifact>;
  readonly probeMp4: (input: string | Uint8Array) => Promise<Mp4ProbeResult>;
  readonly pollTimeoutMs?: number;
  readonly signal?: AbortSignal;
  readonly tmpDir: string;
  readonly maxBytes: number;
  readonly knownSecrets?: readonly (string | Buffer)[];
  readonly resolveReferenceImageBase64?: (sha256: string) => Promise<string | null>;
}

export interface MediaAdapterRequest {
  readonly kind: MediaAdapterKind;
  readonly endpoint: string;
  readonly model: string;
  readonly prompt: string;
  readonly duration?: string;
  readonly resolution?: string;
  readonly aspectRatio?: string;
  readonly audio?: boolean;
  readonly referenceImageSha256?: string;
  readonly referenceImageBase64?: string;
  readonly extraParams?: Readonly<Record<string, unknown>>;
}

export interface MediaAdapterJob {
  readonly kind: MediaAdapterKind;
  readonly endpoint: string;
  readonly model: string;
  readonly remoteJobId: string;
  readonly downloadUrl?: string;
}

export type MediaSubmitResult =
  | {
      readonly kind: "sync";
      readonly stored: StoredMediaArtifact;
      readonly receiptId: string;
    }
  | {
      readonly kind: "queued";
      readonly remoteJobId: string;
      readonly downloadUrl?: string;
    }
  | {
      readonly kind: "rejected";
      readonly httpStatus: number;
      readonly code: string;
    };

export type MediaPollResult =
  | { readonly status: "pending" }
  | { readonly status: "ready"; readonly stored: StoredMediaArtifact }
  | { readonly status: "ready_url"; readonly downloadUrl: string }
  | { readonly status: "failed"; readonly code: string };

export interface MediaAdapter {
  readonly id: string;
  readonly kinds: readonly MediaAdapterKind[];
  quote?(
    req: MediaAdapterRequest,
    ctx: MediaAdapterContext,
  ): Promise<{ readonly costMicros: number }>;
  submit(
    req: MediaAdapterRequest,
    ctx: MediaAdapterContext,
    sink: MediaArtifactSink,
  ): Promise<MediaSubmitResult>;
  poll(
    job: MediaAdapterJob,
    ctx: MediaAdapterContext,
    sink: MediaArtifactSink,
  ): Promise<MediaPollResult>;
  complete?(job: MediaAdapterJob, ctx: MediaAdapterContext): Promise<void>;
  cancel?(job: MediaAdapterJob, ctx: MediaAdapterContext): Promise<void>;
}

export class MediaAdapterRegistry {
  private readonly adapters = new Map<string, MediaAdapter>();

  register(adapter: MediaAdapter): void {
    const id = ProviderAdapterIdSchema.parse(adapter.id);
    if (adapter.kinds.length === 0) {
      throw new RangeError(`MediaAdapter '${id}' must support at least one media kind`);
    }
    if (this.adapters.has(id)) {
      throw new Error(`MediaAdapter '${id}' is already registered`);
    }
    this.adapters.set(id, adapter);
  }

  get(adapterId: string): MediaAdapter | null {
    return this.adapters.get(adapterId) ?? null;
  }

  require(adapterId: string): MediaAdapter {
    const found = this.get(adapterId);
    if (!found) {
      throw new Error(`Unknown media adapter '${adapterId}'`);
    }
    return found;
  }

  has(adapterId: string): boolean {
    return this.adapters.has(adapterId);
  }

  list(): readonly MediaAdapter[] {
    return [...this.adapters.values()];
  }
}

function removeTempBestEffort(filePath: string): void {
  try {
    rmSync(filePath, { force: true });
  } catch (err) {
    const code =
      typeof err === "object" && err !== null && "code" in err
        ? String((err as { code?: unknown }).code)
        : "unknown";
    if (code !== "ENOENT") {
      process.stderr.write(`media-adapter: temp cleanup error (${code})\n`);
    }
  }
}

const MAX_JPEG_HEADER_SEGMENTS = 1024;
const JPEG_SOF_MARKERS = new Set([
  0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf,
]);

interface ImageHeaderInfo {
  readonly contentType: string;
  readonly width: number;
  readonly height: number;
}

function parsePngHeader(header: Buffer): ImageHeaderInfo | null {
  if (
    header.length >= 24 &&
    header[0] === 0x89 &&
    header[1] === 0x50 &&
    header[2] === 0x4e &&
    header[3] === 0x47 &&
    header[4] === 0x0d &&
    header[5] === 0x0a &&
    header[6] === 0x1a &&
    header[7] === 0x0a &&
    header.subarray(12, 16).toString("ascii") === "IHDR"
  ) {
    const width = header.readUInt32BE(16);
    const height = header.readUInt32BE(20);
    if (width > 0 && height > 0) {
      return { contentType: "image/png", width, height };
    }
  }
  return null;
}

function parseWebpHeader(header: Buffer): ImageHeaderInfo | null {
  if (
    header.length < 25 ||
    header.subarray(0, 4).toString("ascii") !== "RIFF" ||
    header.subarray(8, 12).toString("ascii") !== "WEBP"
  ) {
    return null;
  }
  const chunkType = header.subarray(12, 16).toString("ascii");
  if (chunkType === "VP8 ") {
    if (
      header.length < 30 ||
      ((header[20] ?? 1) & 1) !== 0 ||
      header[23] !== 0x9d ||
      header[24] !== 0x01 ||
      header[25] !== 0x2a
    ) {
      return null;
    }
    const width = header.readUInt16LE(26) & 0x3fff;
    const height = header.readUInt16LE(28) & 0x3fff;
    return width > 0 && height > 0 ? { contentType: "image/webp", width, height } : null;
  }
  if (chunkType === "VP8L") {
    if (header.length < 25 || header[20] !== 0x2f) {
      return null;
    }
    const bits = header.readUInt32LE(21);
    const width = (bits & 0x3fff) + 1;
    const height = ((bits >>> 14) & 0x3fff) + 1;
    return width > 0 && height > 0 ? { contentType: "image/webp", width, height } : null;
  }
  if (chunkType === "VP8X") {
    if (header.length < 30) {
      return null;
    }
    const width = ((header[24] ?? 0) | ((header[25] ?? 0) << 8) | ((header[26] ?? 0) << 16)) + 1;
    const height = ((header[27] ?? 0) | ((header[28] ?? 0) << 8) | ((header[29] ?? 0) << 16)) + 1;
    return width > 0 && height > 0 ? { contentType: "image/webp", width, height } : null;
  }
  return null;
}

function parseJpegHeaderFromBuffer(buf: Buffer): ImageHeaderInfo | null {
  if (buf.length < 4 || buf[0] !== 0xff || buf[1] !== 0xd8) {
    return null;
  }
  let pos = 2;
  let segments = 0;
  while (pos < buf.length && segments < MAX_JPEG_HEADER_SEGMENTS) {
    segments += 1;
    if (buf[pos] !== 0xff) {
      return null;
    }
    while (pos < buf.length && buf[pos] === 0xff) {
      pos += 1;
    }
    if (pos >= buf.length) return null;
    const marker = buf[pos] ?? 0;
    pos += 1;
    if (marker === 0xd9 || marker === 0xda) {
      return null;
    }
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) {
      continue;
    }
    if (pos + 2 > buf.length) return null;
    const segLen = buf.readUInt16BE(pos);
    if (segLen < 2 || pos + segLen > buf.length) return null;
    if (JPEG_SOF_MARKERS.has(marker)) {
      if (segLen < 7) return null;
      const height = buf.readUInt16BE(pos + 3);
      const width = buf.readUInt16BE(pos + 5);
      return width > 0 && height > 0 ? { contentType: "image/jpeg", width, height } : null;
    }
    pos += segLen;
  }
  return null;
}

async function readJpegHeaderFromHandle(
  handle: Awaited<ReturnType<typeof open>>,
): Promise<ImageHeaderInfo | null> {
  const probeBuf = Buffer.alloc(64 * 1024);
  const { bytesRead } = await handle.read(probeBuf, 0, probeBuf.length, 0);
  if (bytesRead < 4) return null;
  const fromPrefix = parseJpegHeaderFromBuffer(probeBuf.subarray(0, bytesRead));
  if (fromPrefix) return fromPrefix;
  if (bytesRead < probeBuf.length) return null;

  const stat = await handle.stat();
  const fileSize = stat.size;
  let pos = 2;
  let segments = 0;
  const small = Buffer.alloc(16);
  while (pos < fileSize && segments < MAX_JPEG_HEADER_SEGMENTS) {
    segments += 1;
    const first = await handle.read(small, 0, 2, pos);
    if (first.bytesRead < 2 || small[0] !== 0xff) return null;
    let marker = small[1] ?? 0;
    pos += 2;
    while (marker === 0xff && pos < fileSize) {
      const next = await handle.read(small, 0, 1, pos);
      if (next.bytesRead < 1) return null;
      marker = small[0] ?? 0;
      pos += 1;
    }
    if (marker === 0xff || marker === 0xd9 || marker === 0xda) {
      return null;
    }
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) {
      continue;
    }
    const lenRead = await handle.read(small, 0, 2, pos);
    if (lenRead.bytesRead < 2) return null;
    const segLen = small.readUInt16BE(0);
    if (segLen < 2 || pos + segLen > fileSize) return null;
    if (JPEG_SOF_MARKERS.has(marker)) {
      if (segLen < 7) return null;
      const sofRead = await handle.read(small, 0, 7, pos);
      if (sofRead.bytesRead < 7) return null;
      const height = small.readUInt16BE(3);
      const width = small.readUInt16BE(5);
      return width > 0 && height > 0 ? { contentType: "image/jpeg", width, height } : null;
    }
    pos += segLen;
  }
  return null;
}

function inspectImageHeader(header: Buffer): ImageHeaderInfo | null {
  if (header.length >= 8 && header[0] === 0x89 && header[1] === 0x50) {
    return parsePngHeader(header);
  }
  if (header.length >= 3 && header[0] === 0xff && header[1] === 0xd8 && header[2] === 0xff) {
    return parseJpegHeaderFromBuffer(header);
  }
  if (
    header.length >= 12 &&
    header.subarray(0, 4).toString("ascii") === "RIFF" &&
    header.subarray(8, 12).toString("ascii") === "WEBP"
  ) {
    return parseWebpHeader(header);
  }
  return null;
}

async function readImageHeaderFromFile(filePath: string): Promise<ImageHeaderInfo | null> {
  const handle = await open(filePath, "r");
  try {
    const buf = Buffer.alloc(64);
    const { bytesRead } = await handle.read(buf, 0, buf.length, 0);
    const slice = buf.subarray(0, bytesRead);
    if (slice.length >= 3 && slice[0] === 0xff && slice[1] === 0xd8 && slice[2] === 0xff) {
      return await readJpegHeaderFromHandle(handle);
    }
    return inspectImageHeader(slice);
  } finally {
    await handle.close();
  }
}

export interface CreateMediaArtifactSinkOptions {
  readonly vault: MediaVaultFileWriter;
  readonly tmpDir?: string;
  readonly maxBytes?: number;
  readonly probeMp4?: (input: string | Uint8Array) => Promise<Mp4ProbeResult>;
}

export function createMediaArtifactSink(opts: CreateMediaArtifactSinkOptions): MediaArtifactSink {
  const dir = opts.tmpDir ?? tmpdir();
  const maxBytes = Math.max(1, opts.maxBytes ?? MEDIA_DOWNLOAD_MAX_BYTES);
  const runProbeMp4 = opts.probeMp4 ?? probeMp4;

  const commitTempFile: MediaArtifactSink["commitTempFile"] = async (input) => {
    try {
      if (input.kind === "video") {
        const probe = await runProbeMp4(input.tmpPath);
        if (probe.bytes > maxBytes) {
          throw new Error(`Media artifact exceeds maxBytes (${maxBytes})`);
        }
        if (
          input.expectedSha256 !== undefined &&
          probe.sha256 !== input.expectedSha256.trim().toLowerCase()
        ) {
          throw new Error("Video artifact sha256 mismatch before vault commit");
        }
        const stored = await opts.vault.putFile(input.tmpPath, probe.sha256);
        return {
          kind: "video",
          vaultRef: stored.vaultRef,
          sha256: stored.sha256,
          bytes: stored.bytes,
          contentType:
            input.contentType === "application/octet-stream" ? "video/mp4" : input.contentType,
          probe,
          width: probe.width,
          height: probe.height,
        };
      }

      const headerInfo = await readImageHeaderFromFile(input.tmpPath);
      if (!headerInfo) {
        throw new Error("Image artifact lacks valid PNG/JPEG/WebP header");
      }
      const stored = await opts.vault.putFile(input.tmpPath, input.expectedSha256);
      if (stored.bytes === 0 || stored.bytes > maxBytes) {
        throw new Error(`Image artifact byte length out of range (${stored.bytes})`);
      }
      return {
        kind: "image",
        vaultRef: stored.vaultRef,
        sha256: stored.sha256,
        bytes: stored.bytes,
        contentType: headerInfo.contentType,
        ...(headerInfo.width !== undefined ? { width: headerInfo.width } : {}),
        ...(headerInfo.height !== undefined ? { height: headerInfo.height } : {}),
      };
    } catch (err) {
      removeTempBestEffort(input.tmpPath);
      throw err;
    }
  };

  const commitBase64: MediaArtifactSink["commitBase64"] = async (input) => {
    const trimmed = input.base64.trim();
    if (trimmed.length === 0) {
      throw new Error("Base64 media payload is empty");
    }
    let rawBase64 = trimmed;
    let inferredMime = input.contentType ?? "image/png";
    const dataUriMatch = DATA_URI_BASE64_RE.exec(trimmed);
    if (dataUriMatch) {
      inferredMime = (dataUriMatch[1] ?? inferredMime).toLowerCase();
      rawBase64 = dataUriMatch[2] ?? "";
    }
    const compact = rawBase64.replace(/\s+/g, "");
    if (compact.length === 0 || !RAW_BASE64_RE.test(compact)) {
      throw new Error("Invalid base64 media payload");
    }
    const estimatedBytes = Math.floor((compact.length * 3) / 4);
    if (estimatedBytes > maxBytes) {
      throw new Error(`Base64 media payload exceeds maxBytes (${maxBytes})`);
    }
    const decoded = Buffer.from(compact, "base64");
    if (decoded.byteLength === 0 || decoded.byteLength > maxBytes) {
      throw new Error("Decoded base64 media payload has invalid byte length");
    }
    const sha256 = createHash("sha256").update(decoded).digest("hex");
    mkdirSync(dir, { recursive: true });
    const tmpPath = join(dir, `af-media-b64-${randomUUID()}.tmp`);
    await writeFile(tmpPath, decoded, { flag: "wx", mode: 0o600 });
    return commitTempFile({
      kind: input.kind,
      tmpPath,
      expectedSha256: sha256,
      contentType: inferredMime,
    });
  };

  return { commitTempFile, commitBase64 };
}

export interface CreateMediaAdapterContextOptions {
  readonly endpoint: string;
  readonly authorization?: string;
  readonly apiHost?: string;
  readonly allowedHosts?: readonly string[] | ReadonlySet<string>;
  readonly downloadAllowedHosts?: readonly string[] | ReadonlySet<string>;
  readonly allowLoopback?: boolean;
  readonly downloadAllowLoopback?: boolean;
  readonly timeoutMs?: number;
  readonly downloadTimeoutMs?: number;
  readonly maxJsonBytes?: number;
  readonly maxBytes?: number;
  readonly signal?: AbortSignal;
  readonly tmpDir?: string;
  readonly knownSecrets?: readonly (string | Buffer)[];
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
  readonly resolveReferenceImageBase64?: (sha256: string) => Promise<string | null>;
}

function serializeRequestBody(
  rawBody: unknown,
  rawHeaders: Readonly<Record<string, string>> | undefined,
  defaultAccept: string | undefined,
): {
  readonly body?: Buffer | Uint8Array | string;
  readonly headers: Record<string, string>;
} {
  const headers: Record<string, string> = {};
  if (rawHeaders) {
    for (const [k, v] of Object.entries(rawHeaders)) {
      headers[k.toLowerCase()] = v;
    }
  }
  if (defaultAccept && !headers.accept) {
    headers.accept = defaultAccept;
  }
  if (rawBody === undefined) {
    return { headers };
  }
  if (typeof rawBody === "string" || Buffer.isBuffer(rawBody) || rawBody instanceof Uint8Array) {
    return { body: rawBody, headers };
  }
  if (!headers["content-type"]) {
    headers["content-type"] = "application/json";
  }
  return { body: JSON.stringify(rawBody), headers };
}

function deriveApiHost(endpoint: string, explicitApiHost: string | undefined): string {
  if (explicitApiHost !== undefined && explicitApiHost.trim().length > 0) {
    return explicitApiHost.trim();
  }
  const parsed = new URL(endpoint);
  return parsed.host;
}

function normalizeAdapterTimeoutMs(raw: number | undefined, fallback: number): number {
  if (raw === undefined) return fallback;
  if (!Number.isFinite(raw) || raw < 1) {
    return 1;
  }
  return Math.floor(raw);
}

export function createMediaAdapterContext(
  opts: CreateMediaAdapterContextOptions,
): MediaAdapterContext {
  const apiHost = deriveApiHost(opts.endpoint, opts.apiHost);
  const tmpDir = opts.tmpDir ?? tmpdir();
  const maxBytes = Math.max(1, opts.maxBytes ?? MEDIA_DOWNLOAD_MAX_BYTES);
  const defaultMaxJsonBytes = Math.max(1, opts.maxJsonBytes ?? DEFAULT_JSON_MAX_BYTES);
  const defaultTimeoutMs = normalizeAdapterTimeoutMs(opts.timeoutMs, DEFAULT_STREAM_TIMEOUT_MS);
  const defaultDownloadTimeoutMs = normalizeAdapterTimeoutMs(
    opts.downloadTimeoutMs ?? opts.timeoutMs,
    DEFAULT_STREAM_TIMEOUT_MS,
  );
  const resolvedKnownSecrets: (string | Buffer)[] = [...(opts.knownSecrets ?? [])];
  if (opts.authorization) {
    const trimmedAuth = opts.authorization.trim();
    if (trimmedAuth.length > 0) {
      const spaceIdx = trimmedAuth.indexOf(" ");
      const authToken = spaceIdx > 0 ? trimmedAuth.slice(spaceIdx + 1).trim() : trimmedAuth;
      if (authToken.length > 0) {
        resolvedKnownSecrets.push(authToken);
      }
    }
  }

  const http: MediaAdapterHttpClient = {
    async json(url, reqOpts) {
      const { body, headers } = serializeRequestBody(
        reqOpts?.body,
        reqOpts?.headers,
        "application/json",
      );
      const res = await pinnedHttpsRequest(url, {
        method: reqOpts?.method ?? "GET",
        headers,
        authorization: opts.authorization,
        apiHost,
        allowedHosts: opts.allowedHosts,
        allowLoopback: opts.allowLoopback,
        body,
        maxJsonBytes: reqOpts?.maxJsonBytes ?? defaultMaxJsonBytes,
        maxBytes: reqOpts?.maxBytes ?? maxBytes,
        timeoutMs: reqOpts?.timeoutMs ?? defaultTimeoutMs,
        ...(reqOpts?.headerTimeoutMs !== undefined
          ? { headerTimeoutMs: reqOpts.headerTimeoutMs }
          : {}),
        signal: reqOpts?.signal ?? opts.signal,
        tmpDir,
        knownSecrets: resolvedKnownSecrets,
        ssrfOptions: opts.ssrfOptions,
        transport: opts.transport,
      });
      if (res.kind !== "json") {
        removeTempBestEffort(res.tmpPath);
        throw new HttpEndpointGateError("invalid_json", "server", null, {
          message: `Expected JSON response but received ${res.contentType}`,
        });
      }
      return {
        status: res.status,
        headers: res.headers,
        body: res.body,
      };
    },

    async stream(url, reqOpts) {
      const { body, headers } = serializeRequestBody(reqOpts?.body, reqOpts?.headers, undefined);
      return pinnedHttpsRequest(url, {
        method: reqOpts?.method ?? "GET",
        headers,
        authorization: opts.authorization,
        apiHost,
        allowedHosts: opts.allowedHosts,
        allowLoopback: opts.allowLoopback,
        body,
        maxJsonBytes: reqOpts?.maxJsonBytes ?? defaultMaxJsonBytes,
        maxBytes: reqOpts?.maxBytes ?? maxBytes,
        timeoutMs: reqOpts?.timeoutMs ?? defaultDownloadTimeoutMs,
        headerTimeoutMs: reqOpts?.headerTimeoutMs ?? defaultTimeoutMs,
        signal: reqOpts?.signal ?? opts.signal,
        tmpDir,
        knownSecrets: resolvedKnownSecrets,
        ssrfOptions: opts.ssrfOptions,
        transport: opts.transport,
      });
    },
  };

  const downloadExternal: MediaAdapterContext["downloadExternal"] = async (url, sink, dlOpts) => {
    const res = await pinnedDownloadExternal(url, {
      apiHost,
      allowedHosts: opts.downloadAllowedHosts,
      allowLoopback: opts.downloadAllowLoopback ?? false,
      authorization: opts.authorization,
      maxJsonBytes: defaultMaxJsonBytes,
      maxBytes: dlOpts?.maxBytes ?? maxBytes,
      timeoutMs: dlOpts?.timeoutMs ?? defaultDownloadTimeoutMs,
      ...(dlOpts?.headerTimeoutMs !== undefined ? { headerTimeoutMs: dlOpts.headerTimeoutMs } : {}),
      signal: dlOpts?.signal ?? opts.signal,
      tmpDir,
      knownSecrets: resolvedKnownSecrets,
      ssrfOptions: opts.ssrfOptions,
      transport: opts.transport,
    });
    if (res.kind !== "file") {
      throw new HttpEndpointGateError("upstream_error", "server", null, {
        message: "External media download unexpectedly returned JSON instead of binary media",
      });
    }
    return sink.commitTempFile({
      kind: dlOpts?.kind ?? "video",
      tmpPath: res.tmpPath,
      expectedSha256: res.sha256,
      contentType: res.contentType,
    });
  };

  return {
    http,
    downloadExternal,
    probeMp4,
    pollTimeoutMs: defaultTimeoutMs,
    signal: opts.signal,
    tmpDir,
    maxBytes,
    knownSecrets: resolvedKnownSecrets,
    resolveReferenceImageBase64: opts.resolveReferenceImageBase64,
  };
}
