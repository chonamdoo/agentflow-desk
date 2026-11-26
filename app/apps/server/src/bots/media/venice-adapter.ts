import { rmSync } from "node:fs";
import { HttpEndpointGateError } from "../../security/http-endpoint-gate";
import {
  assertMetadataFreeOfSecrets,
  type MediaAdapter,
  type MediaAdapterContext,
  type MediaAdapterJob,
  type MediaAdapterRequest,
  type MediaArtifactSink,
  type MediaPollResult,
  type MediaSubmitResult,
} from "./media-adapter";

const VENICE_IMAGE_JSON_MAX_BYTES = 32 * 1024 * 1024;

export type VenicePollFailureCode =
  | "venice_failed"
  | "venice_error"
  | "venice_cancelled"
  | "venice_expired"
  | "venice_http_4xx"
  | "venice_invalid_poll_body"
  | "venice_unknown_poll_status"
  | "venice_completed_without_media"
  | "venice_poll_unsupported_kind";

export class MediaReferenceImageError extends Error {
  readonly code = "reference_image_unavailable" as const;

  constructor(message: string) {
    super(message);
    this.name = "MediaReferenceImageError";
  }
}

function joinEndpointUrl(baseEndpoint: string, relativePath: string): string {
  const base = baseEndpoint.trim().replace(/\/+$/, "");
  const suffix = relativePath.startsWith("/") ? relativePath : `/${relativePath}`;
  return `${base}${suffix}`;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function readNonEmptyString(value: unknown, maxLen = 256): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 && trimmed.length <= maxLen ? trimmed : null;
}

function mapVeniceFailureStatus(status: string): VenicePollFailureCode | null {
  switch (status) {
    case "failed":
      return "venice_failed";
    case "error":
      return "venice_error";
    case "cancelled":
    case "canceled":
      return "venice_cancelled";
    case "expired":
      return "venice_expired";
    default:
      return null;
  }
}

function parsePositiveUsd(raw: unknown): number | null {
  let usd: number;
  if (typeof raw === "number") {
    usd = raw;
  } else if (typeof raw === "string" && /^\d+(?:\.\d+)?$/.test(raw.trim())) {
    usd = Number(raw.trim());
  } else {
    return null;
  }
  return Number.isFinite(usd) && usd > 0 ? usd : null;
}

function extractImageModelPriceUsd(body: unknown, modelId: string): number | null {
  const obj = asRecord(body);
  const rawList = Array.isArray(body)
    ? body
    : Array.isArray(obj?.data)
      ? obj.data
      : Array.isArray(obj?.models)
        ? obj.models
        : [];
  for (const item of rawList) {
    const entry = asRecord(item);
    if (!entry || entry.id !== modelId) continue;
    const specPricing = asRecord(asRecord(asRecord(entry.model_spec)?.pricing)?.generation);
    const directPricing = asRecord(asRecord(entry.pricing)?.generation);
    const usd = parsePositiveUsd(specPricing?.usd) ?? parsePositiveUsd(directPricing?.usd);
    if (usd !== null) {
      return usd;
    }
  }
  return null;
}

function mapClientRejection(
  err: unknown,
): { readonly httpStatus: number; readonly code: string } | null {
  if (!(err instanceof HttpEndpointGateError)) return null;
  if (
    err.code === "upstream_http_error" &&
    err.upstreamStatus !== undefined &&
    err.upstreamStatus >= 400 &&
    err.upstreamStatus < 500
  ) {
    return {
      httpStatus: err.upstreamStatus,
      code: `http_${err.upstreamStatus}`,
    };
  }
  return null;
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
      process.stderr.write(`venice-adapter: temp cleanup error (${code})\n`);
    }
  }
}

function extractImageBase64(body: unknown): string | null {
  const obj = asRecord(body);
  if (!obj) return null;

  if (Array.isArray(obj.images) && obj.images.length > 0) {
    const first = obj.images[0];
    if (typeof first === "string" && first.trim().length > 0) {
      return first;
    }
    const firstObj = asRecord(first);
    if (firstObj && typeof firstObj.b64_json === "string" && firstObj.b64_json.trim().length > 0) {
      return firstObj.b64_json;
    }
  }

  if (Array.isArray(obj.data) && obj.data.length > 0) {
    const first = asRecord(obj.data[0]);
    if (first && typeof first.b64_json === "string" && first.b64_json.trim().length > 0) {
      return first.b64_json;
    }
  }

  return null;
}

function deriveReceiptId(
  headers: Readonly<Record<string, string>>,
  bodyObj: Record<string, unknown> | null,
  sha256: string,
): string {
  const bodyId = bodyObj ? readNonEmptyString(bodyObj.id) : null;
  if (bodyId) return bodyId;
  const headerId =
    readNonEmptyString(headers["x-venice-request-id"]) ??
    readNonEmptyString(headers["x-request-id"]);
  if (headerId) return headerId;
  return `venice:image:${sha256.slice(0, 24)}`;
}

async function resolveReferenceImage(
  req: MediaAdapterRequest,
  ctx: MediaAdapterContext,
): Promise<string | undefined> {
  if (req.referenceImageBase64 !== undefined && req.referenceImageBase64.trim().length > 0) {
    return req.referenceImageBase64.trim();
  }
  if (req.referenceImageSha256 !== undefined) {
    if (!ctx.resolveReferenceImageBase64) {
      throw new MediaReferenceImageError(
        `Reference image '${req.referenceImageSha256}' cannot be resolved without a vault resolver`,
      );
    }
    const resolved = await ctx.resolveReferenceImageBase64(req.referenceImageSha256);
    if (resolved === null || resolved.trim().length === 0) {
      throw new MediaReferenceImageError(
        `Reference image '${req.referenceImageSha256}' is missing or unavailable in vault`,
      );
    }
    return resolved.trim();
  }
  return undefined;
}

function toImageDataUri(raw: string): string {
  if (raw.startsWith("data:")) return raw;
  return `data:image/png;base64,${raw}`;
}

function parseQuoteUsd(body: unknown): number {
  const obj = asRecord(body);
  if (!obj) {
    throw new Error("Venice video quote response must be a JSON object");
  }
  const raw = obj.quote;
  let usd: number;
  if (typeof raw === "number") {
    usd = raw;
  } else if (typeof raw === "string" && /^\d+(?:\.\d+)?$/.test(raw.trim())) {
    usd = Number(raw.trim());
  } else {
    throw new Error("Venice video quote response missing numeric quote field");
  }
  if (!Number.isFinite(usd) || usd < 0) {
    throw new Error("Venice video quote must be a non-negative finite number");
  }
  return usd;
}

async function submitVeniceImage(
  req: MediaAdapterRequest,
  ctx: MediaAdapterContext,
  sink: MediaArtifactSink,
): Promise<MediaSubmitResult> {
  const referenceImage = await resolveReferenceImage(req, ctx);
  const payload: Record<string, unknown> = {
    ...(req.extraParams ?? {}),
    model: req.model,
    prompt: req.prompt,
  };
  if (req.aspectRatio !== undefined) {
    payload.aspect_ratio = req.aspectRatio;
  }
  if (referenceImage !== undefined) {
    payload.image = referenceImage;
  }

  let res: Awaited<ReturnType<MediaAdapterContext["http"]["stream"]>>;
  try {
    res = await ctx.http.stream(joinEndpointUrl(req.endpoint, "/image/generate"), {
      method: "POST",
      body: payload,
      maxJsonBytes: Math.min(VENICE_IMAGE_JSON_MAX_BYTES, ctx.maxBytes),
      maxBytes: ctx.maxBytes,
      signal: ctx.signal,
    });
  } catch (err) {
    const rejected = mapClientRejection(err);
    if (rejected) {
      return { kind: "rejected", httpStatus: rejected.httpStatus, code: rejected.code };
    }
    throw err;
  }

  if (res.kind === "file") {
    if (!res.contentType.startsWith("image/")) {
      removeTempBestEffort(res.tmpPath);
      throw new Error(`Unexpected binary content-type for Venice image: ${res.contentType}`);
    }
    const stored = await sink.commitTempFile({
      kind: "image",
      tmpPath: res.tmpPath,
      expectedSha256: res.sha256,
      contentType: res.contentType,
    });
    const receiptId = deriveReceiptId(res.headers, null, stored.sha256);
    assertMetadataFreeOfSecrets(receiptId, ctx.knownSecrets, "receiptId");
    return {
      kind: "sync",
      stored,
      receiptId,
    };
  }

  const base64 = extractImageBase64(res.body);
  if (!base64) {
    throw new Error("Venice image JSON response missing base64 image payload");
  }
  const stored = await sink.commitBase64({
    kind: "image",
    base64,
    contentType: "image/png",
  });
  const receiptId = deriveReceiptId(res.headers, asRecord(res.body), stored.sha256);
  assertMetadataFreeOfSecrets(receiptId, ctx.knownSecrets, "receiptId");
  return {
    kind: "sync",
    stored,
    receiptId,
  };
}

async function submitVeniceVideo(
  req: MediaAdapterRequest,
  ctx: MediaAdapterContext,
): Promise<MediaSubmitResult> {
  const referenceImage = await resolveReferenceImage(req, ctx);
  const payload: Record<string, unknown> = {
    ...(req.extraParams ?? {}),
    model: req.model,
    prompt: req.prompt,
  };
  if (req.duration !== undefined) payload.duration = req.duration;
  if (req.resolution !== undefined) payload.resolution = req.resolution;
  if (req.aspectRatio !== undefined) payload.aspect_ratio = req.aspectRatio;
  if (req.audio !== undefined) payload.audio = req.audio;
  if (referenceImage !== undefined) payload.image_url = toImageDataUri(referenceImage);

  let res: Awaited<ReturnType<MediaAdapterContext["http"]["json"]>>;
  try {
    res = await ctx.http.json(joinEndpointUrl(req.endpoint, "/video/queue"), {
      method: "POST",
      body: payload,
      signal: ctx.signal,
    });
  } catch (err) {
    const rejected = mapClientRejection(err);
    if (rejected) {
      return { kind: "rejected", httpStatus: rejected.httpStatus, code: rejected.code };
    }
    throw err;
  }

  const obj = asRecord(res.body);
  const queueId = obj ? readNonEmptyString(obj.queue_id) : null;
  if (!queueId) {
    throw new Error("Venice video queue response missing queue_id");
  }
  assertMetadataFreeOfSecrets(queueId, ctx.knownSecrets, "remoteJobId");
  const downloadUrl = obj ? readNonEmptyString(obj.download_url, 2048) : null;
  if (downloadUrl) {
    assertMetadataFreeOfSecrets(downloadUrl, ctx.knownSecrets, "downloadUrl");
  }
  return {
    kind: "queued",
    remoteJobId: queueId,
    ...(downloadUrl ? { downloadUrl } : {}),
  };
}

async function pollVeniceVideo(
  job: MediaAdapterJob,
  ctx: MediaAdapterContext,
  sink: MediaArtifactSink,
): Promise<MediaPollResult> {
  const payload = {
    queue_id: job.remoteJobId,
    model: job.model,
    delete_media_on_completion: false,
  };

  let res: Awaited<ReturnType<MediaAdapterContext["http"]["stream"]>>;
  try {
    res = await ctx.http.stream(joinEndpointUrl(job.endpoint, "/video/retrieve"), {
      method: "POST",
      body: payload,
      maxBytes: ctx.maxBytes,
      ...(ctx.pollTimeoutMs !== undefined ? { headerTimeoutMs: ctx.pollTimeoutMs } : {}),
      signal: ctx.signal,
    });
  } catch (err) {
    const rejected = mapClientRejection(err);
    if (rejected) {
      if (rejected.httpStatus === 429) {
        return { status: "pending" };
      }
      return { status: "failed", code: "venice_http_4xx" };
    }
    throw err;
  }

  if (res.kind === "file") {
    if (res.contentType !== "video/mp4" && res.contentType !== "application/octet-stream") {
      removeTempBestEffort(res.tmpPath);
      throw new Error(`Unexpected binary content-type for Venice video: ${res.contentType}`);
    }
    const stored = await sink.commitTempFile({
      kind: "video",
      tmpPath: res.tmpPath,
      expectedSha256: res.sha256,
      contentType: res.contentType,
    });
    return { status: "ready", stored };
  }

  const obj = asRecord(res.body);
  if (!obj) {
    return { status: "failed", code: "venice_invalid_poll_body" };
  }

  const downloadUrl = readNonEmptyString(obj.download_url, 2048);
  const status = typeof obj.status === "string" ? obj.status.trim().toLowerCase() : "";
  const failureCode = mapVeniceFailureStatus(status);
  if (failureCode !== null) {
    return { status: "failed", code: failureCode };
  }

  if (
    status === "processing" ||
    status === "queued" ||
    status === "pending" ||
    status === "in_progress" ||
    status === "running"
  ) {
    return { status: "pending" };
  }

  if (
    status === "completed" ||
    status === "complete" ||
    status === "succeeded" ||
    status === "done"
  ) {
    const resolvedUrl = downloadUrl ?? job.downloadUrl ?? null;
    if (resolvedUrl) {
      assertMetadataFreeOfSecrets(resolvedUrl, ctx.knownSecrets, "downloadUrl");
      return { status: "ready_url", downloadUrl: resolvedUrl };
    }
    return { status: "failed", code: "venice_completed_without_media" };
  }

  if (status.length === 0 && downloadUrl) {
    assertMetadataFreeOfSecrets(downloadUrl, ctx.knownSecrets, "downloadUrl");
    return { status: "ready_url", downloadUrl };
  }

  if (
    status.length === 0 &&
    (typeof obj.average_execution_time === "number" || typeof obj.execution_duration === "number")
  ) {
    return { status: "pending" };
  }

  return { status: "failed", code: "venice_unknown_poll_status" };
}

export function createVeniceMediaAdapter(): MediaAdapter {
  return {
    id: "venice",
    kinds: ["image", "video"] as const,

    async quote(req, ctx) {
      if (req.kind === "image") {
        const res = await ctx.http.json(joinEndpointUrl(req.endpoint, "/models?type=image"), {
          method: "GET",
          signal: ctx.signal,
        });
        const usd = extractImageModelPriceUsd(res.body, req.model);
        return { costMicros: usd !== null ? Math.ceil(usd * 1_000_000) : 0 };
      }
      const payload: Record<string, unknown> = {
        model: req.model,
      };
      if (req.duration !== undefined) payload.duration = req.duration;
      if (req.resolution !== undefined) payload.resolution = req.resolution;
      if (req.aspectRatio !== undefined) payload.aspect_ratio = req.aspectRatio;
      if (req.audio !== undefined) payload.audio = req.audio;

      const res = await ctx.http.json(joinEndpointUrl(req.endpoint, "/video/quote"), {
        method: "POST",
        body: payload,
        signal: ctx.signal,
      });
      const usd = parseQuoteUsd(res.body);
      return { costMicros: Math.round(usd * 1_000_000) };
    },

    async submit(req, ctx, sink) {
      if (req.kind === "image") {
        return submitVeniceImage(req, ctx, sink);
      }
      return submitVeniceVideo(req, ctx);
    },

    async poll(job, ctx, sink) {
      if (job.kind !== "video") {
        return { status: "failed", code: "venice_poll_unsupported_kind" };
      }
      return pollVeniceVideo(job, ctx, sink);
    },

    async complete(job, ctx) {
      const res = await ctx.http.stream(joinEndpointUrl(job.endpoint, "/video/complete"), {
        method: "POST",
        body: { queue_id: job.remoteJobId },
        signal: ctx.signal,
      });
      if (res.kind === "file") {
        removeTempBestEffort(res.tmpPath);
      }
    },
  };
}
