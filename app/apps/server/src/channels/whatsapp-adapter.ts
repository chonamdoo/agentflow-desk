import { createHmac } from "node:crypto";
import type { ChannelActionTicket } from "./action-tickets";
import {
  assertHttpsApiBaseUrl,
  assertSafeOutboundContent,
  buildActionTicketCard,
  computeCredentialFingerprint,
  constantTimeEqualHex,
  constantTimeEqualUtf8,
  createDefaultMessengerTransport,
  createSuppressedDeliveryResult,
  DEFAULT_PROVIDER_METADATA,
  extractActionCommandFromCallback,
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

const WHATSAPP_DEFAULT_API_BASE = "https://graph.facebook.com";
const WHATSAPP_DEFAULT_API_VERSION = "v21.0";
const WHATSAPP_PHONE_NUMBER_ID_RE = /^\d{5,32}$/;
const WHATSAPP_SIGNATURE_RE = /^sha256=([0-9a-fA-F]{64})$/;

export interface WhatsAppAdapterConfig {
  readonly accessToken: string;
  readonly phoneNumberId: string;
  readonly appSecret: string;
  readonly verifyToken?: string;
  readonly apiBaseUrl?: string;
  readonly apiVersion?: string;
  readonly transport?: MessengerHttpTransport;
  readonly now?: () => number;
}

export function signWhatsAppWebhookBody(opts: {
  readonly appSecret: string;
  readonly rawBody: string | Buffer;
}): string {
  const buf = Buffer.isBuffer(opts.rawBody) ? opts.rawBody : Buffer.from(opts.rawBody, "utf8");
  const digest = createHmac("sha256", opts.appSecret).update(buf).digest("hex");
  return `sha256=${digest}`;
}

export class WhatsAppChannelAdapter implements MessengerConnector {
  readonly provider = "whatsapp" as const;
  readonly mode = "webhook" as const;
  readonly signatureAlgorithm = DEFAULT_PROVIDER_METADATA.whatsapp.signatureAlgorithm;
  readonly signatureHeader = DEFAULT_PROVIDER_METADATA.whatsapp.signatureHeader;

  private readonly accessToken: string;
  private readonly phoneNumberId: string;
  private readonly appSecret: string;
  private readonly verifyToken: string | undefined;
  private readonly apiBaseUrl: string;
  private readonly apiVersion: string;
  private readonly transport: MessengerHttpTransport;
  private readonly now: () => number;
  private readonly credentialFingerprint: string;
  private signatureVerified = false;
  private lastInboundAt: string | null = null;
  private lastOutboundAt: string | null = null;
  private lastError: string | null = null;

  constructor(config: WhatsAppAdapterConfig) {
    const accessToken = config.accessToken.trim();
    if (accessToken.length < 16 || /\s/.test(accessToken)) {
      throw new MessengerAdapterError(
        400,
        "invalid_whatsapp_access_token",
        "WhatsApp access token must be at least 16 non-whitespace characters",
      );
    }
    const phoneNumberId = config.phoneNumberId.trim();
    if (!WHATSAPP_PHONE_NUMBER_ID_RE.test(phoneNumberId)) {
      throw new MessengerAdapterError(
        400,
        "invalid_whatsapp_phone_number_id",
        "WhatsApp phoneNumberId must be 5-32 digits",
      );
    }
    const appSecret = config.appSecret.trim();
    if (Buffer.byteLength(appSecret, "utf8") < MIN_CONNECTOR_SECRET_BYTES) {
      throw new MessengerAdapterError(
        400,
        "invalid_whatsapp_app_secret",
        "WhatsApp appSecret must be at least 16 bytes",
      );
    }
    const verifyToken = config.verifyToken?.trim();
    if (verifyToken !== undefined && verifyToken.length > 0 && verifyToken.length < 8) {
      throw new MessengerAdapterError(
        400,
        "invalid_whatsapp_verify_token",
        "WhatsApp verifyToken must be at least 8 characters",
      );
    }
    const apiVersion = (config.apiVersion ?? WHATSAPP_DEFAULT_API_VERSION).trim();
    if (!/^v\d+\.\d+$/.test(apiVersion)) {
      throw new MessengerAdapterError(
        400,
        "invalid_whatsapp_api_version",
        "WhatsApp apiVersion must match v<major>.<minor>",
      );
    }
    this.accessToken = accessToken;
    this.phoneNumberId = phoneNumberId;
    this.appSecret = appSecret;
    this.verifyToken = verifyToken && verifyToken.length > 0 ? verifyToken : undefined;
    this.apiBaseUrl = assertHttpsApiBaseUrl(
      config.apiBaseUrl ?? WHATSAPP_DEFAULT_API_BASE,
      "WhatsApp Graph API base URL",
    );
    this.apiVersion = apiVersion;
    this.transport = config.transport ?? createDefaultMessengerTransport();
    this.now = config.now ?? Date.now;
    this.credentialFingerprint = computeCredentialFingerprint(accessToken);
  }

  verifySubscriptionChallenge(query: {
    readonly mode: string | undefined;
    readonly token: string | undefined;
    readonly challenge: string | undefined;
  }): string {
    if (!this.verifyToken) {
      throw new MessengerAdapterError(
        403,
        "whatsapp_verify_token_unconfigured",
        "WhatsApp webhook verifyToken is not configured",
      );
    }
    if (
      query.mode !== "subscribe" ||
      !query.token ||
      !query.challenge ||
      !constantTimeEqualUtf8(this.verifyToken, query.token)
    ) {
      throw new MessengerAdapterError(
        403,
        "whatsapp_challenge_rejected",
        "WhatsApp webhook verification challenge failed",
      );
    }
    return query.challenge;
  }

  verifyWebhookSignature(input: MessengerWebhookInput): boolean {
    const headers = normalizeHeadersMap(input.headers);
    const sigHeader = headers.get(this.signatureHeader);
    if (!sigHeader) return false;
    const match = WHATSAPP_SIGNATURE_RE.exec(sigHeader);
    if (!match?.[1]) return false;
    const expected = signWhatsAppWebhookBody({
      appSecret: this.appSecret,
      rawBody: input.rawBody,
    });
    const ok = constantTimeEqualHex(expected.slice("sha256=".length), match[1]);
    if (ok) {
      this.signatureVerified = true;
    }
    return ok;
  }

  normalizeInboundWebhook(input: MessengerWebhookInput): NormalizedInboundResult {
    if (!this.verifyWebhookSignature(input)) {
      this.lastError = "invalid_whatsapp_signature";
      throw new MessengerAdapterError(
        401,
        "invalid_connector_signature",
        "WhatsApp X-Hub-Signature-256 verification failed",
      );
    }
    const body = parseWebhookJsonBody(input.rawBody);
    const entries = Array.isArray(body.entry) ? body.entry : [];
    for (const rawEntry of entries) {
      if (!rawEntry || typeof rawEntry !== "object") continue;
      const changes = Array.isArray((rawEntry as Record<string, unknown>).changes)
        ? ((rawEntry as Record<string, unknown>).changes as unknown[])
        : [];
      for (const rawChange of changes) {
        if (!rawChange || typeof rawChange !== "object") continue;
        const value = (rawChange as Record<string, unknown>).value as
          | Record<string, unknown>
          | undefined;
        if (!value || typeof value !== "object") continue;
        const messages = Array.isArray(value.messages) ? value.messages : [];
        const firstMsg = messages[0] as Record<string, unknown> | undefined;
        if (!firstMsg || typeof firstMsg !== "object") {
          if (Array.isArray(value.statuses) && value.statuses.length > 0) {
            return { kind: "ignored", reason: "status_receipt_ignored", rawEventType: "statuses" };
          }
          continue;
        }
        const from = typeof firstMsg.from === "string" ? firstMsg.from : undefined;
        const msgId = typeof firstMsg.id === "string" ? firstMsg.id : undefined;
        const msgType = typeof firstMsg.type === "string" ? firstMsg.type : "";
        if (!from || !msgId) {
          return {
            kind: "ignored",
            reason: "incomplete_whatsapp_message",
            rawEventType: msgType || "message",
          };
        }

        const safeSender = toSafeEnvelopeId(from, "wa_u");
        const safeMessageId = toSafeEnvelopeId(msgId, "wa_m");

        if (msgType === "text") {
          const textObj = firstMsg.text as Record<string, unknown> | undefined;
          const bodyText = typeof textObj?.body === "string" ? textObj.body : undefined;
          if (bodyText === undefined) {
            return { kind: "ignored", reason: "empty_text_body", rawEventType: "text" };
          }
          return {
            kind: "message",
            payload: {
              provider: "whatsapp",
              senderId: safeSender,
              channelId: safeSender,
              messageId: safeMessageId,
              text: bodyText,
            },
            replyTarget: { channelId: safeSender },
            rawEventType: "text",
          };
        }

        if (msgType === "interactive") {
          const interactive = firstMsg.interactive as Record<string, unknown> | undefined;
          const buttonReply = interactive?.button_reply as Record<string, unknown> | undefined;
          const listReply = interactive?.list_reply as Record<string, unknown> | undefined;
          const replyId =
            typeof buttonReply?.id === "string"
              ? buttonReply.id
              : typeof listReply?.id === "string"
                ? listReply.id
                : "";
          if (replyId.trim().length === 0) {
            return {
              kind: "ignored",
              reason: "empty_interactive_reply",
              rawEventType: "interactive",
            };
          }
          const mapped = extractActionCommandFromCallback(replyId);
          return {
            kind: "message",
            payload: {
              provider: "whatsapp",
              senderId: safeSender,
              channelId: safeSender,
              messageId: safeMessageId,
              text: mapped.text,
            },
            replyTarget: { channelId: safeSender },
            ...(mapped.callbackActionId ? { callbackActionId: mapped.callbackActionId } : {}),
            rawEventType: "interactive",
          };
        }

        return {
          kind: "ignored",
          reason: `unsupported_whatsapp_message_type:${msgType || "unknown"}`,
          rawEventType: msgType || "unknown",
        };
      }
    }

    return { kind: "ignored", reason: "no_messages_in_webhook", rawEventType: "webhook" };
  }

  formatOutboundPayload(request: OutboundDeliveryRequest): Readonly<Record<string, unknown>> {
    const normalized = resolveDeliverableOutboundRequest(request);
    return this.formatNormalizedOutboundPayload(normalized);
  }

  private formatNormalizedOutboundPayload(
    normalized: OutboundDeliveryRequest,
  ): Readonly<Record<string, unknown>> {
    if (normalized.card?.buttons && normalized.card.buttons.length > 0) {
      return Object.freeze({
        messaging_product: "whatsapp",
        recipient_type: "individual",
        to: normalized.channelId,
        type: "interactive",
        interactive: {
          type: "button",
          header: {
            type: "text",
            text: normalized.card.title.slice(0, 60),
          },
          body: {
            text: normalized.card.body.slice(0, 1_024),
          },
          ...(normalized.card.expiresAt
            ? { footer: { text: `Expires ${normalized.card.expiresAt}`.slice(0, 60) } }
            : {}),
          action: {
            buttons: normalized.card.buttons.slice(0, 3).map((button) => ({
              type: "reply",
              reply: {
                id: `approve:${button.actionId}`.slice(0, 256),
                title: button.label.slice(0, 20),
              },
            })),
          },
        },
      });
    }
    const text = normalized.card
      ? renderCardFallbackText(normalized.card)
      : (normalized.text ?? "");
    return Object.freeze({
      messaging_product: "whatsapp",
      recipient_type: "individual",
      to: normalized.channelId,
      type: "text",
      text: {
        preview_url: false,
        body: text.slice(0, 4_096),
      },
    });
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
        url: `${this.apiBaseUrl}/${this.apiVersion}/${this.phoneNumberId}/messages`,
        method: "POST",
        headers: {
          "content-type": "application/json",
          authorization: `Bearer ${this.accessToken}`,
        },
        body: JSON.stringify(payload),
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok) {
        const errObj = parsed.error as Record<string, unknown> | undefined;
        const message =
          typeof errObj?.message === "string"
            ? errObj.message
            : `WhatsApp Cloud API returned HTTP ${response.status}`;
        const safeError = sanitizeSecretError(message, [
          this.accessToken,
          this.appSecret,
          this.verifyToken,
        ]);
        this.lastError = safeError;
        return {
          ok: false,
          provider: this.provider,
          channelId: request.channelId,
          externalMessageId: null,
          status: response.status,
          deliveredAt,
          errorCode: "whatsapp_api_error",
          errorMessage: safeError,
        };
      }
      const messages = Array.isArray(parsed.messages) ? parsed.messages : [];
      const first = messages[0] as Record<string, unknown> | undefined;
      const messageId = typeof first?.id === "string" ? first.id : null;
      this.lastOutboundAt = deliveredAt;
      this.lastError = null;
      return {
        ok: true,
        provider: this.provider,
        channelId: request.channelId,
        externalMessageId: messageId,
        status: response.status,
        deliveredAt,
      };
    } catch (error) {
      const safeError = sanitizeSecretError(
        error instanceof Error ? error.message : String(error),
        [this.accessToken, this.appSecret, this.verifyToken],
      );
      this.lastError = safeError;
      return {
        ok: false,
        provider: this.provider,
        channelId: request.channelId,
        externalMessageId: null,
        status: 502,
        deliveredAt,
        errorCode: "whatsapp_transport_error",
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

  recordInboundSuccess(atIso: string): void {
    this.lastInboundAt = atIso;
    this.lastError = null;
  }

  recordError(message: string): void {
    this.lastError = sanitizeSecretError(message, [
      this.accessToken,
      this.appSecret,
      this.verifyToken,
    ]);
  }

  getPublicStatus(): MessengerAdapterStatus {
    return Object.freeze({
      provider: this.provider,
      configured: true,
      enabled: true,
      mode: this.mode,
      webhookPath: DEFAULT_PROVIDER_METADATA.whatsapp.webhookPath,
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
