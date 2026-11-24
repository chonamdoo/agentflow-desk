import type { WakeTurnContext } from "../af/wake-provenance";
import {
  DELIVERY_ID_RE,
  decodeStrictUtf8,
  EVENT_TYPE_RE,
  EXTERNAL_ALLOWED_ACTIONS,
  EXTERNAL_FORBIDDEN_VERBS,
  type ExternalAllowedAction,
  type ExternalForbiddenVerb,
  type ExternalProvenanceMetadata,
  type ExternalRequestedAction,
  type ExternalWebhookEvent,
  MIN_SIGNING_SECRET_BYTES,
  normalizeWebhookHeaders,
  parseJsonObjectSafe,
  parseWebhookProvider,
  signWebhookPayload,
  TIMESTAMP_SEC_RE,
  verifyWebhookSignature,
  WEBHOOK_PROVIDERS,
  WebhookIngressError,
  type WebhookIngressStatus,
  type WebhookProvider,
  WebhookProviderSchema,
} from "./webhook-crypto";

export {
  EXTERNAL_ALLOWED_ACTIONS,
  EXTERNAL_FORBIDDEN_VERBS,
  type ExternalAllowedAction,
  type ExternalForbiddenVerb,
  type ExternalProvenanceMetadata,
  type ExternalRequestedAction,
  type ExternalWebhookEvent,
  signWebhookPayload,
  verifyWebhookSignature,
  WEBHOOK_PROVIDERS,
  WebhookIngressError,
  type WebhookIngressStatus,
  type WebhookProvider,
  WebhookProviderSchema,
};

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
      readonly provenance: ExternalProvenanceMetadata;
      readonly wakeContext: WakeTurnContext;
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
const DEDUP_SAFETY_BUFFER_SECONDS = 60;
const DEFAULT_MAX_SEEN_DELIVERIES = 4_096;
const ALLOWED_ACTION_SET: ReadonlySet<string> = new Set(EXTERNAL_ALLOWED_ACTIONS);

function requirePositiveIntOption(
  value: number | undefined,
  defaultValue: number,
  minValue: number,
  name: string,
): number {
  const resolved = value === undefined ? defaultValue : value;
  if (typeof resolved !== "number" || !Number.isInteger(resolved) || resolved < minValue) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_config",
      `Webhook option ${name} must be an integer >= ${minValue}`,
    );
  }
  return resolved;
}

function normalizeStringListOption(
  items: readonly string[] | undefined,
  name: string,
): readonly string[] | undefined {
  if (items === undefined) return undefined;
  if (!Array.isArray(items)) {
    throw new WebhookIngressError(
      400,
      "invalid_webhook_config",
      `Webhook option ${name} must be an array of non-empty strings`,
    );
  }
  const normalized: string[] = [];
  for (const item of items) {
    if (typeof item !== "string" || item.trim().length === 0) {
      throw new WebhookIngressError(
        400,
        "invalid_webhook_config",
        `Webhook option ${name} must contain only non-empty strings`,
      );
    }
    normalized.push(item.trim().toLowerCase());
  }
  return Object.freeze(normalized);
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

export function assertExternalProvenanceAllowsAction(
  provenance: ExternalProvenanceMetadata,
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
  private readonly inFlightDeliveries = new Set<string>();

  constructor(opts: SignedWebhookIngressOptions) {
    if (!Array.isArray(opts.sources) || opts.sources.length === 0) {
      throw new WebhookIngressError(
        400,
        "invalid_webhook_config",
        "At least one signed webhook source must be configured",
      );
    }
    for (const source of opts.sources) {
      this.registerSource(source);
    }
    this.maxBodyBytes = requirePositiveIntOption(
      opts.maxBodyBytes,
      DEFAULT_MAX_BODY_BYTES,
      1,
      "maxBodyBytes",
    );
    this.maxReplaySkewSeconds = requirePositiveIntOption(
      opts.maxReplaySkewSeconds,
      DEFAULT_MAX_REPLAY_SKEW_SECONDS,
      1,
      "maxReplaySkewSeconds",
    );
    this.maxFutureSkewSeconds = requirePositiveIntOption(
      opts.maxFutureSkewSeconds,
      DEFAULT_MAX_FUTURE_SKEW_SECONDS,
      0,
      "maxFutureSkewSeconds",
    );
    const minSafeDedupTtlMs =
      (this.maxReplaySkewSeconds + this.maxFutureSkewSeconds + DEDUP_SAFETY_BUFFER_SECONDS) * 1_000;
    const requestedDedupTtlMs = requirePositiveIntOption(
      opts.dedupTtlMs,
      minSafeDedupTtlMs,
      1,
      "dedupTtlMs",
    );
    this.dedupTtlMs = Math.max(requestedDedupTtlMs, minSafeDedupTtlMs);
    this.maxSeenDeliveries = requirePositiveIntOption(
      opts.maxSeenDeliveries,
      DEFAULT_MAX_SEEN_DELIVERIES,
      1,
      "maxSeenDeliveries",
    );
    this.preFilter = opts.preFilter;
    this.onAccepted = opts.onAccepted;
    this.now = opts.now ?? Date.now;
  }

  async ingest(request: RawSignedWebhookRequest): Promise<WebhookIngressResult> {
    const provider = parseWebhookProvider(request.provider);
    const source = this.sourcesByProvider.get(provider);
    if (!source) {
      throw new WebhookIngressError(
        403,
        "webhook_provider_unconfigured",
        `Webhook provider is not configured: ${provider}`,
      );
    }

    const nowMs = this.now();
    const rawBodyBuf = this.validateRawBodyBuffer(request.rawBody);
    const verified = this.verifyEnvelopeAndSignature(source, request.headers, rawBodyBuf, nowMs);
    const dedupKey = `${provider}:${verified.deliveryId}`;

    if (this.isDuplicateDelivery(dedupKey, nowMs)) {
      return {
        accepted: false,
        outcome: "duplicate",
        dispatched: false,
        provider,
        deliveryId: verified.deliveryId,
        provenance: verified.provenance,
        wakeContext: verified.wakeContext,
      };
    }

    const payload = parseJsonObjectSafe(decodeStrictUtf8(rawBodyBuf));
    const event: ExternalWebhookEvent = Object.freeze({
      provider,
      deliveryId: verified.deliveryId,
      eventType: verified.eventType,
      timestampSec: verified.timestampSec,
      payload,
      provenance: verified.provenance,
      wakeContext: verified.wakeContext,
    });

    const filterDecision = this.evaluatePreFilter(source, event);
    if (!filterDecision.accept) {
      this.commitDelivery(dedupKey, nowMs);
      return {
        accepted: false,
        outcome: "filtered",
        dispatched: false,
        filterReason: filterDecision.reason,
        event,
      };
    }

    this.reserveInFlightDelivery(dedupKey, nowMs);
    try {
      if (this.onAccepted) {
        await this.onAccepted(event);
      }
    } catch (err) {
      this.inFlightDeliveries.delete(dedupKey);
      throw err;
    }
    this.inFlightDeliveries.delete(dedupKey);
    this.commitDelivery(dedupKey, nowMs);
    return {
      accepted: true,
      outcome: "dispatched",
      dispatched: true,
      event,
    };
  }

  private registerSource(source: WebhookSourceConfig): void {
    const provider = parseWebhookProvider(source.provider);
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
    const allowedEventTypes = normalizeStringListOption(
      source.allowedEventTypes,
      "allowedEventTypes",
    );
    const ignoredActions = normalizeStringListOption(source.ignoredActions, "ignoredActions");
    this.sourcesByProvider.set(
      provider,
      Object.freeze({
        provider,
        signingSecrets: Object.freeze([...source.signingSecrets]),
        ...(allowedEventTypes ? { allowedEventTypes } : {}),
        ...(ignoredActions ? { ignoredActions } : {}),
        ignoreBotSenders: source.ignoreBotSenders ?? true,
      }),
    );
  }

  private validateRawBodyBuffer(rawBody: string | Buffer): Buffer {
    const rawBodyBuf = Buffer.isBuffer(rawBody) ? rawBody : Buffer.from(rawBody, "utf8");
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
    return rawBodyBuf;
  }

  private verifyEnvelopeAndSignature(
    source: WebhookSourceConfig,
    rawHeaders: Readonly<Record<string, string | undefined>>,
    rawBodyBuf: Buffer,
    nowMs: number,
  ): {
    readonly deliveryId: string;
    readonly eventType: string;
    readonly timestampSec: number;
    readonly provenance: ExternalProvenanceMetadata;
    readonly wakeContext: WakeTurnContext;
  } {
    const headers = normalizeWebhookHeaders(rawHeaders);
    const timestampHeader = headers.get("x-webhook-timestamp");
    if (!timestampHeader || !TIMESTAMP_SEC_RE.test(timestampHeader)) {
      throw new WebhookIngressError(
        401,
        "missing_or_invalid_webhook_timestamp",
        "Webhook request requires a valid integer X-Webhook-Timestamp header",
      );
    }
    const timestampSec = Number(timestampHeader);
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

    const signatureValid = verifyWebhookSignature({
      secrets: source.signingSecrets,
      provider: source.provider,
      timestampSec,
      deliveryId,
      eventType,
      rawBody: rawBodyBuf,
      signatureHeader: headers.get("x-webhook-signature"),
    });
    if (!signatureValid) {
      throw new WebhookIngressError(
        401,
        "invalid_webhook_signature",
        "Webhook HMAC-SHA256 signature verification failed",
      );
    }

    const provenance: ExternalProvenanceMetadata = Object.freeze({
      source: "external",
      provider: source.provider,
      deliveryId,
      eventType,
      untrusted: true,
      canInvokeStartSession: false,
      canMutateAfLedger: false,
      requiresHumanApprovalForMutation: true,
      verifiedAt: new Date(nowMs).toISOString(),
    });
    const wakeContext: WakeTurnContext = Object.freeze({
      provenance: "external",
      userTurnId: null,
      turnNo: 0,
    });
    return { deliveryId, eventType, timestampSec, provenance, wakeContext };
  }

  private evaluatePreFilter(
    source: WebhookSourceConfig,
    event: ExternalWebhookEvent,
  ): WebhookPreFilterResult {
    const normalizedEventType = event.eventType.toLowerCase();
    if (source.allowedEventTypes && !source.allowedEventTypes.includes(normalizedEventType)) {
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
      const result = this.preFilter(event);
      if (
        typeof result !== "object" ||
        result === null ||
        typeof result.accept !== "boolean" ||
        (!result.accept && (typeof result.reason !== "string" || result.reason.trim().length === 0))
      ) {
        throw new WebhookIngressError(
          400,
          "invalid_prefilter_result",
          "Webhook preFilter must return { accept: true } or { accept: false, reason }",
        );
      }
      return result;
    }
    return { accept: true };
  }

  private pruneExpiredDeliveries(nowMs: number): void {
    for (const [key, expiresAtMs] of this.seenDeliveries.entries()) {
      if (nowMs >= expiresAtMs) {
        this.seenDeliveries.delete(key);
      }
    }
  }

  private isDuplicateDelivery(dedupKey: string, nowMs: number): boolean {
    this.pruneExpiredDeliveries(nowMs);
    if (this.inFlightDeliveries.has(dedupKey)) return true;
    const existingExpiry = this.seenDeliveries.get(dedupKey);
    return existingExpiry !== undefined && nowMs < existingExpiry;
  }

  private reserveInFlightDelivery(dedupKey: string, nowMs: number): void {
    this.pruneExpiredDeliveries(nowMs);
    if (this.seenDeliveries.size + this.inFlightDeliveries.size >= this.maxSeenDeliveries) {
      throw new WebhookIngressError(
        429,
        "webhook_dedup_capacity_exceeded",
        "Signed webhook deduplication window is at capacity",
      );
    }
    this.inFlightDeliveries.add(dedupKey);
  }

  private commitDelivery(dedupKey: string, nowMs: number): void {
    this.pruneExpiredDeliveries(nowMs);
    if (
      !this.seenDeliveries.has(dedupKey) &&
      this.seenDeliveries.size + this.inFlightDeliveries.size >= this.maxSeenDeliveries
    ) {
      throw new WebhookIngressError(
        429,
        "webhook_dedup_capacity_exceeded",
        "Signed webhook deduplication window is at capacity",
      );
    }
    this.seenDeliveries.set(dedupKey, nowMs + this.dedupTtlMs);
  }
}
