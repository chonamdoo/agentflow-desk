import { createHmac, timingSafeEqual } from "node:crypto";
import { z } from "zod";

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

export interface ExternalProvenanceTag {
  readonly source: "external";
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
  readonly provenance: ExternalProvenanceTag;
}

export type WebhookPreFilterResult =
  | { readonly accept: true }
  | { readonly accept: false; readonly reason: string };

export interface WebhookSourceConfig {
  readonly provider: WebhookProvider;
  readonly signingSecrets: readonly string[];
  readonly allowedEventTypes?: readonly string[];
  readonly ignoredActions?: readonly string[];
  readonly ignoreBotSenders?: boolean;
}

export interface SignedWebhookIngressOptions {
  readonly sources: readonly WebhookSourceConfig[];
  readonly maxBodyBytes?: number;
  readonly maxReplaySkewSeconds?: number;
  readonly maxFutureSkewSeconds?: number;
  readonly dedupTtlMs?: number;
  readonly maxSeenDeliveries?: number;
  readonly preFilter?: (event: ExternalWebhookEvent) => WebhookPreFilterResult;
  readonly onAccepted?: (event: ExternalWebhookEvent) => Promise<void> | void;
  readonly now?: () => number;
}

export interface RawSignedWebhookRequest {
  readonly provider: WebhookProvider;
  readonly headers: Readonly<Record<string, string | undefined>>;
  readonly rawBody: string | Buffer;
}

export type WebhookIngressResult =
  | {
      readonly accepted: true;
      readonly outcome: "dispatched";
      readonly dispatched: true;
      readonly event: ExternalWebhookEvent;
    }
  | {
      readonly accepted: false;
      readonly outcome: "duplicate";
      readonly dispatched: false;
      readonly provider: WebhookProvider;
      readonly deliveryId: string;
      readonly provenance: ExternalProvenanceTag;
    }
  | {
      readonly accepted: false;
      readonly outcome: "filtered";
      readonly dispatched: false;
      readonly filterReason: string;
      readonly event: ExternalWebhookEvent;
    };

const DEFAULT_MAX_BODY_BYTES = 256 * 1024;
const DEFAULT_MAX_REPLAY_SKEW_SECONDS = 300;
const DEFAULT_MAX_FUTURE_SKEW_SECONDS = 60;
const DEFAULT_MAX_SEEN_DELIVERIES = 4_096;
const MIN_SIGNING_SECRET_BYTES = 16;

const DELIVERY_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:@-]{0,127}$/;
const EVENT_TYPE_RE = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/;
const TIMESTAMP_SEC_RE = /^\d{1,12}$/;
const SIGNATURE_HEX_RE = /^sha256=([0-9a-fA-F]{64})$/;
const FORBIDDEN_PROTO_KEYS: ReadonlySet<string> = new Set([
  "__proto__",
  "constructor",
  "prototype",
]);
const ALLOWED_ACTION_SET: ReadonlySet<string> = new Set(EXTERNAL_ALLOWED_ACTIONS);

export const WebhookProviderSchema = z.enum(WEBHOOK_PROVIDERS);

function normalizeHeaders(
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

function parseJsonObjectSafe(rawText: string): Readonly<Record<string, unknown>> {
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
  return Object.freeze(parsed as Record<string, unknown>);
}

function isBotPayload(payload: Readonly<Record<string, unknown>>): boolean {
  if (payload.bot === true) return true;
  const sender = payload.sender;
  if (typeof sender === "object" && sender !== null && !Array.isArray(sender)) {
    const senderObj = sender as Record<string, unknown>;
    if (senderObj.type === "Bot" || senderObj.is_bot === true || senderObj.bot === true) {
      return true;
    }
  }
  return false;
}

function extractPayloadAction(payload: Readonly<Record<string, unknown>>): string | undefined {
  return typeof payload.action === "string" ? payload.action.trim().toLowerCase() : undefined;
}

export function signWebhookPayload(opts: {
  readonly secret: string;
  readonly timestampSec: number;
  readonly rawBody: string | Buffer;
}): string {
  if (
    typeof opts.secret !== "string" ||
    Buffer.byteLength(opts.secret, "utf8") < MIN_SIGNING_SECRET_BYTES
  ) {
    throw new WebhookIngressError(
      400,
      "weak_signing_secret",
      `Webhook signing secret must be at least ${MIN_SIGNING_SECRET_BYTES} bytes`,
    );
  }
  if (!Number.isInteger(opts.timestampSec) || opts.timestampSec < 0) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_timestamp",
      "Webhook timestamp must be a non-negative integer in Unix seconds",
    );
  }
  const bodyBuf = Buffer.isBuffer(opts.rawBody) ? opts.rawBody : Buffer.from(opts.rawBody, "utf8");
  const prefixBuf = Buffer.from(`${opts.timestampSec}.`, "utf8");
  const digest = createHmac("sha256", opts.secret).update(prefixBuf).update(bodyBuf).digest("hex");
  return `sha256=${digest}`;
}

export function verifyWebhookSignature(opts: {
  readonly secrets: readonly string[];
  readonly timestampSec: number;
  readonly rawBody: Buffer;
  readonly signatureHeader: string | undefined;
}): boolean {
  if (!opts.signatureHeader) return false;
  const match = SIGNATURE_HEX_RE.exec(opts.signatureHeader);
  if (!match?.[1]) return false;
  const providedBytes = Buffer.from(match[1], "hex");
  if (providedBytes.length !== 32) return false;
  const prefixBuf = Buffer.from(`${opts.timestampSec}.`, "utf8");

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

export function assertExternalProvenanceAllowsAction(
  provenance: ExternalProvenanceTag,
  requestedAction: ExternalRequestedAction,
): void {
  if (
    provenance.source !== "external" ||
    provenance.untrusted !== true ||
    provenance.canInvokeStartSession !== false ||
    provenance.canMutateAfLedger !== false
  ) {
    throw new WebhookIngressError(
      403,
      "invalid_external_provenance",
      "Event must carry valid untrusted external provenance",
    );
  }
  if (!ALLOWED_ACTION_SET.has(requestedAction)) {
    throw new WebhookIngressError(
      403,
      "external_provenance_escalation_denied",
      `External provenance cannot invoke privileged action (${requestedAction}) without explicit human approval (needs_human)`,
    );
  }
}

export class SignedWebhookIngress {
  private readonly sourcesByProvider = new Map<WebhookProvider, WebhookSourceConfig>();
  private readonly maxBodyBytes: number;
  private readonly maxReplaySkewSeconds: number;
  private readonly maxFutureSkewSeconds: number;
  private readonly dedupTtlMs: number;
  private readonly maxSeenDeliveries: number;
  private readonly preFilter: ((event: ExternalWebhookEvent) => WebhookPreFilterResult) | undefined;
  private readonly onAccepted: ((event: ExternalWebhookEvent) => Promise<void> | void) | undefined;
  private readonly now: () => number;
  private readonly seenDeliveries = new Map<string, number>();

  constructor(opts: SignedWebhookIngressOptions) {
    if (!Array.isArray(opts.sources) || opts.sources.length === 0) {
      throw new WebhookIngressError(
        400,
        "invalid_webhook_config",
        "At least one signed webhook source must be configured",
      );
    }
    for (const source of opts.sources) {
      const provider = WebhookProviderSchema.parse(source.provider);
      if (this.sourcesByProvider.has(provider)) {
        throw new WebhookIngressError(
          400,
          "duplicate_webhook_source",
          `Duplicate webhook source configuration for provider: ${provider}`,
        );
      }
      if (!Array.isArray(source.signingSecrets) || source.signingSecrets.length === 0) {
        throw new WebhookIngressError(
          400,
          "weak_signing_secret",
          `Webhook source ${provider} requires at least one signing secret`,
        );
      }
      for (const secret of source.signingSecrets) {
        if (
          typeof secret !== "string" ||
          Buffer.byteLength(secret, "utf8") < MIN_SIGNING_SECRET_BYTES
        ) {
          throw new WebhookIngressError(
            400,
            "weak_signing_secret",
            `Webhook signing secret for ${provider} must be at least ${MIN_SIGNING_SECRET_BYTES} bytes`,
          );
        }
      }
      this.sourcesByProvider.set(
        provider,
        Object.freeze({
          provider,
          signingSecrets: Object.freeze([...source.signingSecrets]),
          ...(source.allowedEventTypes
            ? { allowedEventTypes: Object.freeze([...source.allowedEventTypes]) }
            : {}),
          ...(source.ignoredActions
            ? {
                ignoredActions: Object.freeze(
                  source.ignoredActions.map((item: string) => item.trim().toLowerCase()),
                ),
              }
            : {}),
          ignoreBotSenders: source.ignoreBotSenders ?? true,
        }),
      );
    }

    this.maxBodyBytes = opts.maxBodyBytes ?? DEFAULT_MAX_BODY_BYTES;
    this.maxReplaySkewSeconds = opts.maxReplaySkewSeconds ?? DEFAULT_MAX_REPLAY_SKEW_SECONDS;
    this.maxFutureSkewSeconds = opts.maxFutureSkewSeconds ?? DEFAULT_MAX_FUTURE_SKEW_SECONDS;
    const minSafeDedupTtlMs = (this.maxReplaySkewSeconds + this.maxFutureSkewSeconds + 60) * 1_000;
    this.dedupTtlMs = Math.max(opts.dedupTtlMs ?? minSafeDedupTtlMs, minSafeDedupTtlMs);
    this.maxSeenDeliveries = opts.maxSeenDeliveries ?? DEFAULT_MAX_SEEN_DELIVERIES;
    this.preFilter = opts.preFilter;
    this.onAccepted = opts.onAccepted;
    this.now = opts.now ?? Date.now;
  }

  async ingest(request: RawSignedWebhookRequest): Promise<WebhookIngressResult> {
    const provider = WebhookProviderSchema.parse(request.provider);
    const source = this.sourcesByProvider.get(provider);
    if (!source) {
      throw new WebhookIngressError(
        403,
        "webhook_provider_unconfigured",
        `Webhook provider is not configured: ${provider}`,
      );
    }

    const rawBodyBuf = Buffer.isBuffer(request.rawBody)
      ? request.rawBody
      : Buffer.from(request.rawBody, "utf8");
    if (rawBodyBuf.byteLength === 0 || rawBodyBuf.byteLength > this.maxBodyBytes) {
      throw new WebhookIngressError(
        413,
        "webhook_payload_size_invalid",
        `Webhook raw body must be between 1 and ${this.maxBodyBytes} bytes`,
      );
    }
    if (rawBodyBuf.includes(0)) {
      throw new WebhookIngressError(
        400,
        "invalid_webhook_payload",
        "Webhook raw body must not contain null bytes",
      );
    }

    const headers = normalizeHeaders(request.headers);
    const timestampHeader = headers.get("x-webhook-timestamp");
    if (!timestampHeader || !TIMESTAMP_SEC_RE.test(timestampHeader)) {
      throw new WebhookIngressError(
        401,
        "missing_or_invalid_webhook_timestamp",
        "Webhook request requires a valid integer X-Webhook-Timestamp header",
      );
    }
    const timestampSec = Number(timestampHeader);
    const nowMs = this.now();
    const nowSec = Math.floor(nowMs / 1_000);
    if (
      timestampSec < nowSec - this.maxReplaySkewSeconds ||
      timestampSec > nowSec + this.maxFutureSkewSeconds
    ) {
      throw new WebhookIngressError(
        401,
        "webhook_timestamp_out_of_window",
        "Webhook timestamp falls outside the accepted replay window",
      );
    }

    const signatureHeader = headers.get("x-webhook-signature");
    const signatureValid = verifyWebhookSignature({
      secrets: source.signingSecrets,
      timestampSec,
      rawBody: rawBodyBuf,
      signatureHeader,
    });
    if (!signatureValid) {
      throw new WebhookIngressError(
        401,
        "invalid_webhook_signature",
        "Webhook HMAC-SHA256 signature verification failed",
      );
    }

    const deliveryId = headers.get("x-webhook-delivery-id") ?? "";
    if (!DELIVERY_ID_RE.test(deliveryId)) {
      throw new WebhookIngressError(
        400,
        "invalid_delivery_id",
        "Webhook request requires a valid X-Webhook-Delivery-Id header",
      );
    }

    const eventType = headers.get("x-webhook-event") ?? "";
    if (!EVENT_TYPE_RE.test(eventType)) {
      throw new WebhookIngressError(
        400,
        "invalid_event_type",
        "Webhook request requires a valid X-Webhook-Event header",
      );
    }

    const provenance: ExternalProvenanceTag = Object.freeze({
      source: "external",
      provider,
      deliveryId,
      eventType,
      untrusted: true,
      canInvokeStartSession: false,
      canMutateAfLedger: false,
      requiresHumanApprovalForMutation: true,
      verifiedAt: new Date(nowMs).toISOString(),
    });

    const isDuplicate = this.checkAndRecordDelivery(provider, deliveryId, nowMs);
    if (isDuplicate) {
      return {
        accepted: false,
        outcome: "duplicate",
        dispatched: false,
        provider,
        deliveryId,
        provenance,
      };
    }

    const payload = parseJsonObjectSafe(rawBodyBuf.toString("utf8"));
    const event: ExternalWebhookEvent = Object.freeze({
      provider,
      deliveryId,
      eventType,
      timestampSec,
      payload,
      provenance,
    });

    const filterDecision = this.evaluatePreFilter(source, event);
    if (!filterDecision.accept) {
      return {
        accepted: false,
        outcome: "filtered",
        dispatched: false,
        filterReason: filterDecision.reason,
        event,
      };
    }

    assertExternalProvenanceAllowsAction(event.provenance, "inbox_proposal");
    if (this.onAccepted) {
      await this.onAccepted(event);
    }
    return {
      accepted: true,
      outcome: "dispatched",
      dispatched: true,
      event,
    };
  }

  private evaluatePreFilter(
    source: WebhookSourceConfig,
    event: ExternalWebhookEvent,
  ): WebhookPreFilterResult {
    if (source.allowedEventTypes && !source.allowedEventTypes.includes(event.eventType)) {
      return { accept: false, reason: `event_type_not_allowed:${event.eventType}` };
    }
    if (source.ignoreBotSenders && isBotPayload(event.payload)) {
      return { accept: false, reason: "bot_sender_ignored" };
    }
    const action = extractPayloadAction(event.payload);
    if (action && source.ignoredActions?.includes(action)) {
      return { accept: false, reason: `noisy_action_ignored:${action}` };
    }
    if (this.preFilter) {
      return this.preFilter(event);
    }
    return { accept: true };
  }

  private checkAndRecordDelivery(
    provider: WebhookProvider,
    deliveryId: string,
    nowMs: number,
  ): boolean {
    for (const [key, expiresAtMs] of this.seenDeliveries.entries()) {
      if (nowMs >= expiresAtMs) {
        this.seenDeliveries.delete(key);
      }
    }
    const key = `${provider}:${deliveryId}`;
    const existingExpiry = this.seenDeliveries.get(key);
    if (existingExpiry !== undefined && nowMs < existingExpiry) {
      return true;
    }
    if (this.seenDeliveries.size >= this.maxSeenDeliveries) {
      throw new WebhookIngressError(
        429,
        "webhook_dedup_capacity_exceeded",
        "Signed webhook deduplication window is at capacity",
      );
    }
    this.seenDeliveries.set(key, nowMs + this.dedupTtlMs);
    return false;
  }
}
