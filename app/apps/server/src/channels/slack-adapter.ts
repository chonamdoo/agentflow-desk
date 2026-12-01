import { createHmac } from "node:crypto";
import type { ChannelActionTicket } from "./action-tickets";
import {
  assertHttpsApiBaseUrl,
  assertSafeOutboundContent,
  buildActionTicketCard,
  computeCredentialFingerprint,
  constantTimeEqualHex,
  createDefaultMessengerTransport,
  createSuppressedDeliveryResult,
  DEFAULT_MAX_WEBHOOK_SKEW_SECONDS,
  DEFAULT_PROVIDER_METADATA,
  extractActionCommandFromCallback,
  isTimestampWithinWindow,
  MessengerAdapterError,
  type MessengerAdapterStatus,
  type MessengerConnector,
  type MessengerHttpTransport,
  type MessengerWebhookInput,
  MIN_CONNECTOR_SECRET_BYTES,
  type NormalizedInboundResult,
  normalizeHeadersMap,
  type OutboundDeliveryRequest,
  type OutboundDeliveryResult,
  parseWebhookJsonBody,
  prepareOutboundDeliveryRequest,
  renderCardFallbackText,
  resolveDeliverableOutboundRequest,
  sanitizeSecretError,
  toSafeEnvelopeId,
} from "./connector-types";
import { decodeStrictUtf8, parseJsonObjectSafe } from "./webhook-crypto";

const SLACK_DEFAULT_API_BASE = "https://slack.com/api";
const SLACK_SIGNATURE_RE = /^v0=([0-9a-fA-F]{64})$/;

export interface SlackAdapterConfig {
  readonly botToken: string;
  readonly signingSecret?: string;
  readonly appToken?: string;
  readonly apiBaseUrl?: string;
  readonly mode?: "webhook" | "socket";
  readonly maxSkewSeconds?: number;
  readonly transport?: MessengerHttpTransport;
  readonly now?: () => number;
}

export function signSlackWebhookBody(opts: {
  readonly signingSecret: string;
  readonly timestampSec: number;
  readonly rawBody: string | Buffer;
}): string {
  const bodyText = Buffer.isBuffer(opts.rawBody) ? opts.rawBody.toString("utf8") : opts.rawBody;
  const baseString = `v0:${opts.timestampSec}:${bodyText}`;
  const digest = createHmac("sha256", opts.signingSecret).update(baseString, "utf8").digest("hex");
  return `v0=${digest}`;
}

function parseSlackBody(
  headers: ReadonlyMap<string, string>,
  rawBody: Buffer,
): Readonly<Record<string, unknown>> {
  const contentType = headers.get("content-type")?.toLowerCase() ?? "";
  if (contentType.includes("application/x-www-form-urlencoded")) {
    const params = new URLSearchParams(decodeStrictUtf8(rawBody));
    const embeddedPayload = params.get("payload");
    if (!embeddedPayload) {
      throw new MessengerAdapterError(
        400,
        "invalid_slack_payload",
        "Slack form payload must include a JSON payload field",
      );
    }
    try {
      return parseJsonObjectSafe(embeddedPayload);
    } catch {
      throw new MessengerAdapterError(
        400,
        "invalid_slack_payload",
        "Slack interactive payload must be a valid JSON object",
      );
    }
  }
  return parseWebhookJsonBody(rawBody);
}

export class SlackChannelAdapter implements MessengerConnector {
  readonly provider = "slack" as const;
  readonly mode: "webhook" | "socket";
  readonly signatureAlgorithm = DEFAULT_PROVIDER_METADATA.slack.signatureAlgorithm;
  readonly signatureHeader = DEFAULT_PROVIDER_METADATA.slack.signatureHeader;

  private readonly botToken: string;
  private readonly signingSecret: string | undefined;
  private readonly appToken: string | undefined;
  private readonly apiBaseUrl: string;
  private readonly maxSkewSeconds: number;
  private readonly transport: MessengerHttpTransport;
  private readonly now: () => number;
  private readonly credentialFingerprint: string;
  private signatureVerified = false;
  private lastInboundAt: string | null = null;
  private lastOutboundAt: string | null = null;
  private lastError: string | null = null;

  constructor(config: SlackAdapterConfig) {
    const botToken = config.botToken.trim();
    if (botToken.length < 16 || /\s/.test(botToken)) {
      throw new MessengerAdapterError(
        400,
        "invalid_slack_bot_token",
        "Slack bot token must be at least 16 non-whitespace characters",
      );
    }
    const appToken = config.appToken?.trim();
    const signingSecret = config.signingSecret?.trim();
    const mode = config.mode ?? (appToken && !signingSecret ? "socket" : "webhook");
    if (mode === "socket") {
      if (!appToken?.startsWith("xapp-")) {
        throw new MessengerAdapterError(
          400,
          "invalid_slack_app_token",
          "Slack socket mode requires an xapp- appToken",
        );
      }
      if (signingSecret && Buffer.byteLength(signingSecret, "utf8") < MIN_CONNECTOR_SECRET_BYTES) {
        throw new MessengerAdapterError(
          400,
          "invalid_slack_signing_secret",
          "Slack signingSecret must be at least 16 bytes when provided",
        );
      }
    } else if (
      !signingSecret ||
      Buffer.byteLength(signingSecret, "utf8") < MIN_CONNECTOR_SECRET_BYTES
    ) {
      throw new MessengerAdapterError(
        400,
        "invalid_slack_signing_secret",
        "Slack signingSecret must be at least 16 bytes",
      );
    }
    this.botToken = botToken;
    this.signingSecret = signingSecret && signingSecret.length > 0 ? signingSecret : undefined;
    this.appToken = appToken;
    this.mode = mode;
    this.apiBaseUrl = assertHttpsApiBaseUrl(
      config.apiBaseUrl ?? SLACK_DEFAULT_API_BASE,
      "Slack API base URL",
    );
    this.maxSkewSeconds = config.maxSkewSeconds ?? DEFAULT_MAX_WEBHOOK_SKEW_SECONDS;
    this.transport = config.transport ?? createDefaultMessengerTransport();
    this.now = config.now ?? Date.now;
    this.credentialFingerprint = computeCredentialFingerprint(botToken);
  }

  verifyWebhookSignature(input: MessengerWebhookInput): boolean {
    if (!this.signingSecret) return false;
    const headers = normalizeHeadersMap(input.headers);
    const tsRaw = headers.get("x-slack-request-timestamp");
    const sigRaw = headers.get(this.signatureHeader);
    if (!tsRaw || !/^\d{1,12}$/.test(tsRaw) || !sigRaw) return false;
    const tsSec = Number(tsRaw);
    const nowMs = input.nowMs ?? this.now();
    if (!isTimestampWithinWindow(tsSec, nowMs, this.maxSkewSeconds)) return false;
    const match = SLACK_SIGNATURE_RE.exec(sigRaw);
    if (!match?.[1]) return false;
    const expected = signSlackWebhookBody({
      signingSecret: this.signingSecret,
      timestampSec: tsSec,
      rawBody: input.rawBody,
    });
    const expectedHex = expected.slice(3);
    const ok = constantTimeEqualHex(expectedHex, match[1]);
    if (ok) {
      this.signatureVerified = true;
    }
    return ok;
  }

  normalizeInboundWebhook(input: MessengerWebhookInput): NormalizedInboundResult {
    if (!this.verifyWebhookSignature(input)) {
      this.lastError = "invalid_slack_signature";
      throw new MessengerAdapterError(
        401,
        "invalid_connector_signature",
        "Slack request signature verification failed",
      );
    }
    const headers = normalizeHeadersMap(input.headers);
    const body = parseSlackBody(headers, input.rawBody);
    return this.normalizePayloadObject(body);
  }

  normalizeSocketEnvelope(envelope: Readonly<Record<string, unknown>>): {
    readonly envelopeId: string | null;
    readonly result: NormalizedInboundResult;
  } {
    const envelopeId = typeof envelope.envelope_id === "string" ? envelope.envelope_id : null;
    const payload = envelope.payload;
    if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
      return {
        envelopeId,
        result: { kind: "ignored", reason: "empty_socket_payload", rawEventType: "socket" },
      };
    }
    return {
      envelopeId,
      result: this.normalizePayloadObject(payload as Readonly<Record<string, unknown>>),
    };
  }

  private normalizePayloadObject(body: Readonly<Record<string, unknown>>): NormalizedInboundResult {
    const bodyType = typeof body.type === "string" ? body.type : "";
    if (bodyType === "url_verification") {
      const challenge = typeof body.challenge === "string" ? body.challenge : "";
      if (challenge.length === 0) {
        throw new MessengerAdapterError(
          400,
          "invalid_slack_challenge",
          "Slack url_verification payload missing challenge",
        );
      }
      return {
        kind: "challenge",
        responseStatus: 200,
        responseBody: { challenge },
      };
    }

    if (bodyType === "block_actions") {
      const user = body.user as Record<string, unknown> | undefined;
      const channel = body.channel as Record<string, unknown> | undefined;
      const actions = Array.isArray(body.actions) ? body.actions : [];
      const firstAction = actions[0] as Record<string, unknown> | undefined;
      const userId = typeof user?.id === "string" ? user.id : undefined;
      const channelId = typeof channel?.id === "string" ? channel.id : undefined;
      const actionValue =
        typeof firstAction?.value === "string"
          ? firstAction.value
          : typeof firstAction?.action_id === "string"
            ? firstAction.action_id
            : "";
      if (!userId || !channelId || actionValue.trim().length === 0) {
        return { kind: "ignored", reason: "incomplete_block_action", rawEventType: bodyType };
      }
      const mapped = extractActionCommandFromCallback(actionValue);
      const triggerId =
        typeof body.trigger_id === "string"
          ? body.trigger_id
          : typeof firstAction?.action_ts === "string"
            ? firstAction.action_ts
            : "0";
      const safeChannel = toSafeEnvelopeId(channelId, "sl_ch");
      return {
        kind: "message",
        payload: {
          provider: "slack",
          senderId: toSafeEnvelopeId(userId, "sl_u"),
          channelId: safeChannel,
          messageId: toSafeEnvelopeId(`sl_act_${triggerId}`, "sl_act"),
          text: mapped.text,
        },
        replyTarget: { channelId: safeChannel },
        ...(mapped.callbackActionId ? { callbackActionId: mapped.callbackActionId } : {}),
        rawEventType: "block_actions",
      };
    }

    if (bodyType === "event_callback") {
      const event = body.event as Record<string, unknown> | undefined;
      if (!event || typeof event !== "object") {
        return { kind: "ignored", reason: "missing_event_body", rawEventType: bodyType };
      }
      const eventType = typeof event.type === "string" ? event.type : "";
      if (eventType !== "message" && eventType !== "app_mention") {
        return {
          kind: "ignored",
          reason: `unsupported_event:${eventType}`,
          rawEventType: eventType,
        };
      }
      if (event.bot_id !== undefined || event.subtype === "bot_message") {
        return { kind: "ignored", reason: "bot_sender_ignored", rawEventType: eventType };
      }
      const userId = typeof event.user === "string" ? event.user : undefined;
      const channelId = typeof event.channel === "string" ? event.channel : undefined;
      const rawText = typeof event.text === "string" ? event.text : undefined;
      const eventTs =
        typeof event.client_msg_id === "string"
          ? event.client_msg_id
          : typeof body.event_id === "string"
            ? body.event_id
            : typeof event.ts === "string"
              ? event.ts
              : undefined;
      if (!userId || !channelId || rawText === undefined || !eventTs) {
        return { kind: "ignored", reason: "incomplete_slack_event", rawEventType: eventType };
      }
      const cleanedText =
        eventType === "app_mention" ? rawText.replace(/^<@[A-Za-z0-9_-]+>\s*/, "") : rawText;
      const safeChannel = toSafeEnvelopeId(channelId, "sl_ch");
      const threadTs = typeof event.thread_ts === "string" ? event.thread_ts : undefined;
      return {
        kind: "message",
        payload: {
          provider: "slack",
          senderId: toSafeEnvelopeId(userId, "sl_u"),
          channelId: safeChannel,
          messageId: toSafeEnvelopeId(`sl_${eventTs}`, "sl"),
          text: cleanedText,
        },
        replyTarget: {
          channelId: safeChannel,
          ...(threadTs ? { threadId: threadTs } : {}),
        },
        rawEventType: eventType,
      };
    }

    return {
      kind: "ignored",
      reason: `unsupported_slack_type:${bodyType || "unknown"}`,
      rawEventType: bodyType || "unknown",
    };
  }

  formatOutboundPayload(request: OutboundDeliveryRequest): Readonly<Record<string, unknown>> {
    const normalized = resolveDeliverableOutboundRequest(request);
    return this.formatNormalizedOutboundPayload(normalized);
  }

  private formatNormalizedOutboundPayload(
    normalized: OutboundDeliveryRequest,
  ): Readonly<Record<string, unknown>> {
    const text = normalized.card
      ? renderCardFallbackText(normalized.card)
      : (normalized.text ?? "");
    const payload: Record<string, unknown> = {
      channel: normalized.channelId,
      text,
    };
    if (normalized.threadId) {
      payload.thread_ts = normalized.threadId;
    }
    if (normalized.card) {
      const blocks: Record<string, unknown>[] = [
        {
          type: "header",
          text: {
            type: "plain_text",
            text: normalized.card.title.slice(0, 150),
          },
        },
        {
          type: "section",
          text: {
            type: "mrkdwn",
            text: normalized.card.body.slice(0, 3_000),
          },
        },
      ];
      if (normalized.card.riskLabel || normalized.card.expiresAt) {
        const metaParts = [
          normalized.card.riskLabel ? `Risk: ${normalized.card.riskLabel}` : null,
          normalized.card.expiresAt ? `Expires: ${normalized.card.expiresAt}` : null,
        ].filter((part): part is string => part !== null);
        blocks.push({
          type: "context",
          elements: [{ type: "mrkdwn", text: metaParts.join(" · ") }],
        });
      }
      if (normalized.card.buttons && normalized.card.buttons.length > 0) {
        blocks.push({
          type: "actions",
          elements: normalized.card.buttons.map((button) => ({
            type: "button",
            text: { type: "plain_text", text: button.label.slice(0, 75) },
            action_id: `approve:${button.actionId}`,
            value: `/approve ${button.actionId}`,
            ...(button.style === "primary" || button.style === "danger"
              ? { style: button.style }
              : {}),
          })),
        });
      }
      payload.blocks = blocks;
    }
    return Object.freeze(payload);
  }

  async sendMessage(request: OutboundDeliveryRequest): Promise<OutboundDeliveryResult> {
    const deliveredAt = new Date(this.now()).toISOString();
    const prepared = prepareOutboundDeliveryRequest(request);
    if (prepared.action === "suppress") {
      return createSuppressedDeliveryResult({
        provider: this.provider,
        channelId: request.channelId,
        deliveredAt,
        reason: prepared.reason,
      });
    }
    assertSafeOutboundContent(prepared.request);
    const payload = this.formatNormalizedOutboundPayload(prepared.request);
    try {
      const response = await this.transport({
        url: `${this.apiBaseUrl}/chat.postMessage`,
        method: "POST",
        headers: {
          "content-type": "application/json; charset=utf-8",
          authorization: `Bearer ${this.botToken}`,
        },
        body: JSON.stringify(payload),
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok || parsed.ok !== true) {
        const errCode = typeof parsed.error === "string" ? parsed.error : `http_${response.status}`;
        const safeError = sanitizeSecretError(`Slack API error: ${errCode}`, [
          this.botToken,
          this.signingSecret,
          this.appToken,
        ]);
        this.lastError = safeError;
        return {
          ok: false,
          provider: this.provider,
          channelId: request.channelId,
          externalMessageId: null,
          status: response.status,
          deliveredAt,
          errorCode: "slack_api_error",
          errorMessage: safeError,
        };
      }
      const ts = typeof parsed.ts === "string" ? parsed.ts : null;
      this.lastOutboundAt = deliveredAt;
      this.lastError = null;
      return {
        ok: true,
        provider: this.provider,
        channelId: request.channelId,
        externalMessageId: ts,
        status: response.status,
        deliveredAt,
      };
    } catch (error) {
      const safeError = sanitizeSecretError(
        error instanceof Error ? error.message : String(error),
        [this.botToken, this.signingSecret, this.appToken],
      );
      this.lastError = safeError;
      return {
        ok: false,
        provider: this.provider,
        channelId: request.channelId,
        externalMessageId: null,
        status: 502,
        deliveredAt,
        errorCode: "slack_transport_error",
        errorMessage: safeError,
      };
    }
  }

  async sendActionTicketCard(
    ticket: ChannelActionTicket,
    opts?: {
      readonly title?: string;
      readonly summary?: string;
      readonly riskLabel?: string;
    },
  ): Promise<OutboundDeliveryResult> {
    return this.sendMessage({
      channelId: ticket.channelId,
      card: buildActionTicketCard(ticket, opts),
    });
  }

  async openSocketConnection(): Promise<string> {
    if (!this.appToken) {
      throw new MessengerAdapterError(
        400,
        "invalid_slack_app_token",
        "Slack Socket Mode requires an xapp- appToken",
      );
    }
    const response = await this.transport({
      url: `${this.apiBaseUrl}/apps.connections.open`,
      method: "POST",
      headers: {
        "content-type": "application/x-www-form-urlencoded",
        authorization: `Bearer ${this.appToken}`,
      },
      body: "",
    });
    const parsed = response.bodyText
      ? (JSON.parse(response.bodyText) as Record<string, unknown>)
      : {};
    if (!response.ok || parsed.ok !== true || typeof parsed.url !== "string" || !parsed.url) {
      const errCode = typeof parsed.error === "string" ? parsed.error : `http_${response.status}`;
      const safeError = sanitizeSecretError(`Slack apps.connections.open failed: ${errCode}`, [
        this.botToken,
        this.signingSecret,
        this.appToken,
      ]);
      this.lastError = safeError;
      throw new MessengerAdapterError(502, "slack_socket_open_failed", safeError);
    }
    return parsed.url;
  }

  async testConnection(): Promise<{
    readonly ok: boolean;
    readonly accountLabel: string | null;
    readonly error?: string;
  }> {
    try {
      const response = await this.transport({
        url: `${this.apiBaseUrl}/auth.test`,
        method: "POST",
        headers: {
          "content-type": "application/x-www-form-urlencoded",
          authorization: `Bearer ${this.botToken}`,
        },
        body: "",
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok || parsed.ok !== true) {
        const err = typeof parsed.error === "string" ? parsed.error : `http_${response.status}`;
        return {
          ok: false,
          accountLabel: null,
          error: sanitizeSecretError(err, [this.botToken, this.signingSecret, this.appToken]),
        };
      }
      const team = typeof parsed.team === "string" ? parsed.team : null;
      const user = typeof parsed.user === "string" ? parsed.user : null;
      const accountLabel = team && user ? `${team} (${user})` : (team ?? user ?? "Slack Bot");
      return { ok: true, accountLabel };
    } catch (error) {
      return {
        ok: false,
        accountLabel: null,
        error: sanitizeSecretError(error instanceof Error ? error.message : String(error), [
          this.botToken,
          this.signingSecret,
          this.appToken,
        ]),
      };
    }
  }

  recordInboundSuccess(atIso: string): void {
    this.lastInboundAt = atIso;
    this.lastError = null;
  }

  recordError(message: string): void {
    this.lastError = sanitizeSecretError(message, [
      this.botToken,
      this.signingSecret,
      this.appToken,
    ]);
  }

  getPublicStatus(): MessengerAdapterStatus {
    return Object.freeze({
      provider: this.provider,
      configured: true,
      enabled: true,
      mode: this.mode,
      webhookPath: DEFAULT_PROVIDER_METADATA.slack.webhookPath,
      signatureAlgorithm: this.signatureAlgorithm,
      signatureHeader: this.signatureHeader,
      signatureVerified: this.signatureVerified,
      hasCredentials: true,
      credentialFingerprint: this.credentialFingerprint,
      lastInboundAt: this.lastInboundAt,
      lastOutboundAt: this.lastOutboundAt,
      lastError: this.lastError,
      pollingActive: false,
    });
  }
}
