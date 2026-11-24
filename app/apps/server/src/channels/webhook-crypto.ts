import { createHmac, timingSafeEqual } from "node:crypto";
import { z } from "zod";
import type { WakeProvenance, WakeTurnContext } from "../af/wake-provenance";

export const WEBHOOK_PROVIDERS = [
  "github",
  "linear",
  "sentry",
  "slack",
  "calendar",
  "mcp_event",
  "custom",
] as const;

export type WebhookProvider = (typeof WEBHOOK_PROVIDERS)[number];

export const EXTERNAL_FORBIDDEN_VERBS = [
  "start_session",
  "af_start",
  "af_act",
  "af_merge",
  "af_abort",
  "af_hold",
  "af_ledger_write",
] as const;

export type ExternalForbiddenVerb = (typeof EXTERNAL_FORBIDDEN_VERBS)[number];

export const EXTERNAL_ALLOWED_ACTIONS = ["inbox_proposal", "board_read", "record_signal"] as const;

export type ExternalAllowedAction = (typeof EXTERNAL_ALLOWED_ACTIONS)[number];
export type ExternalRequestedAction = ExternalAllowedAction | ExternalForbiddenVerb;
export type WebhookIngressStatus = 400 | 401 | 403 | 409 | 413 | 429;

export class WebhookIngressError extends Error {
  constructor(
    readonly status: WebhookIngressStatus,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "WebhookIngressError";
  }
}

export interface ExternalProvenanceMetadata {
  readonly source: Extract<WakeProvenance, "external">;
  readonly provider: WebhookProvider;
  readonly deliveryId: string;
  readonly eventType: string;
  readonly untrusted: true;
  readonly canInvokeStartSession: false;
  readonly canMutateAfLedger: false;
  readonly requiresHumanApprovalForMutation: true;
  readonly verifiedAt: string;
}

export interface ExternalWebhookEvent {
  readonly provider: WebhookProvider;
  readonly deliveryId: string;
  readonly eventType: string;
  readonly timestampSec: number;
  readonly payload: Readonly<Record<string, unknown>>;
  readonly provenance: ExternalProvenanceMetadata;
  readonly wakeContext: WakeTurnContext;
}

export const MIN_SIGNING_SECRET_BYTES = 16;
export const DELIVERY_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:@-]{0,127}$/;
export const EVENT_TYPE_RE = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/;
export const TIMESTAMP_SEC_RE = /^\d{1,12}$/;
const SIGNATURE_HEX_RE = /^sha256=([0-9a-fA-F]{64})$/;
const FORBIDDEN_PROTO_KEYS: ReadonlySet<string> = new Set([
  "__proto__",
  "constructor",
  "prototype",
]);
const STRICT_UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

export const WebhookProviderSchema = z.enum(WEBHOOK_PROVIDERS);

export function parseWebhookProvider(raw: unknown): WebhookProvider {
  const parsed = WebhookProviderSchema.safeParse(raw);
  if (!parsed.success) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_provider",
      `Unsupported webhook provider: ${String(raw)}`,
    );
  }
  return parsed.data;
}

export function normalizeWebhookHeaders(
  headers: Readonly<Record<string, string | undefined>>,
): ReadonlyMap<string, string> {
  const lowered = new Map<string, string>();
  for (const [rawKey, rawValue] of Object.entries(headers)) {
    if (rawValue === undefined) continue;
    const key = rawKey.toLowerCase();
    const value = rawValue.trim();
    if (lowered.has(key) && lowered.get(key) !== value) {
      throw new WebhookIngressError(
        400,
        "conflicting_webhook_headers",
        `Conflicting duplicate webhook header: ${key}`,
      );
    }
    lowered.set(key, value);
  }
  return lowered;
}

export function decodeStrictUtf8(rawBodyBuf: Buffer): string {
  try {
    return STRICT_UTF8_DECODER.decode(rawBodyBuf);
  } catch {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_payload",
      "Webhook body must be valid UTF-8",
    );
  }
}

export function deepFreezeObject<T>(value: T, seen = new WeakSet<object>()): T {
  if (typeof value !== "object" || value === null) return value;
  const obj = value as object;
  if (seen.has(obj)) return value;
  seen.add(obj);
  if (Array.isArray(value)) {
    for (const item of value) {
      deepFreezeObject(item, seen);
    }
  } else {
    for (const child of Object.values(value as Record<string, unknown>)) {
      deepFreezeObject(child, seen);
    }
  }
  return Object.freeze(value);
}

export function parseJsonObjectSafe(rawText: string): Readonly<Record<string, unknown>> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText, (key, value) => {
      if (FORBIDDEN_PROTO_KEYS.has(key)) {
        throw new WebhookIngressError(
          400,
          "invalid_webhook_payload",
          `Forbidden JSON property key: ${key}`,
        );
      }
      return value;
    });
  } catch (err) {
    if (err instanceof WebhookIngressError) throw err;
    throw new WebhookIngressError(
      400,
      "invalid_webhook_payload",
      "Webhook body must be valid JSON",
    );
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_payload",
      "Webhook JSON payload must be a plain object",
    );
  }
  return deepFreezeObject(parsed as Record<string, unknown>);
}

function buildCanonicalSigningPrefix(opts: {
  readonly provider: WebhookProvider;
  readonly timestampSec: number;
  readonly deliveryId: string;
  readonly eventType: string;
}): Buffer {
  return Buffer.from(
    `v1\n${opts.provider}\n${opts.timestampSec}\n${opts.deliveryId}\n${opts.eventType}\n`,
    "utf8",
  );
}

export function signWebhookPayload(opts: {
  readonly secret: string;
  readonly provider: WebhookProvider;
  readonly timestampSec: number;
  readonly deliveryId: string;
  readonly eventType: string;
  readonly rawBody: string | Buffer;
}): string {
  const provider = parseWebhookProvider(opts.provider);
  if (
    typeof opts.secret !== "string" ||
    Buffer.byteLength(opts.secret, "utf8") < MIN_SIGNING_SECRET_BYTES
  ) {
    throw new RangeError(
      `Webhook signing secret must be at least ${MIN_SIGNING_SECRET_BYTES} bytes`,
    );
  }
  if (!Number.isInteger(opts.timestampSec) || opts.timestampSec < 0) {
    throw new RangeError("Webhook timestamp must be a non-negative integer in Unix seconds");
  }
  if (!DELIVERY_ID_RE.test(opts.deliveryId)) {
    throw new RangeError("Webhook deliveryId must match safe identifier syntax");
  }
  if (!EVENT_TYPE_RE.test(opts.eventType)) {
    throw new RangeError("Webhook eventType must match safe identifier syntax");
  }
  const bodyBuf = Buffer.isBuffer(opts.rawBody) ? opts.rawBody : Buffer.from(opts.rawBody, "utf8");
  const prefixBuf = buildCanonicalSigningPrefix({
    provider,
    timestampSec: opts.timestampSec,
    deliveryId: opts.deliveryId,
    eventType: opts.eventType,
  });
  const digest = createHmac("sha256", opts.secret).update(prefixBuf).update(bodyBuf).digest("hex");
  return `sha256=${digest}`;
}

export function verifyWebhookSignature(opts: {
  readonly secrets: readonly string[];
  readonly provider: WebhookProvider;
  readonly timestampSec: number;
  readonly deliveryId: string;
  readonly eventType: string;
  readonly rawBody: Buffer;
  readonly signatureHeader: string | undefined;
}): boolean {
  if (!opts.signatureHeader) return false;
  const match = SIGNATURE_HEX_RE.exec(opts.signatureHeader);
  if (!match?.[1]) return false;
  const providedBytes = Buffer.from(match[1], "hex");
  if (providedBytes.length !== 32) return false;
  const prefixBuf = buildCanonicalSigningPrefix({
    provider: opts.provider,
    timestampSec: opts.timestampSec,
    deliveryId: opts.deliveryId,
    eventType: opts.eventType,
  });

  let matched = false;
  for (const secret of opts.secrets) {
    const expectedBytes = createHmac("sha256", secret)
      .update(prefixBuf)
      .update(opts.rawBody)
      .digest();
    if (
      expectedBytes.length === providedBytes.length &&
      timingSafeEqual(expectedBytes, providedBytes)
    ) {
      matched = true;
    }
  }
  return matched;
}
