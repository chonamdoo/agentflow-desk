import type { ChannelActionTicket } from "./action-tickets";
import {
  assertHttpsApiBaseUrl,
  assertSafeOutboundContent,
  buildActionTicketCard,
  computeCredentialFingerprint,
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

const TELEGRAM_BOT_TOKEN_RE = /^\d{5,20}:[A-Za-z0-9_-]{20,128}$/;
const TELEGRAM_SECRET_TOKEN_RE = /^[A-Za-z0-9_-]{16,256}$/;
const TELEGRAM_DEFAULT_API_BASE = "https://api.telegram.org";
const TELEGRAM_CALLBACK_MAX_BYTES = 64;

export interface TelegramAdapterConfig {
  readonly botToken: string;
  readonly webhookSecretToken?: string;
  readonly apiBaseUrl?: string;
  readonly mode?: "webhook" | "polling";
  readonly initialUpdateOffset?: number;
  readonly transport?: MessengerHttpTransport;
  readonly now?: () => number;
}

export interface TelegramPollResult {
  readonly updatesFetched: number;
  readonly nextOffset: number;
  readonly messages: readonly Extract<NormalizedInboundResult, { readonly kind: "message" }>[];
}

function encodeTelegramChannelId(rawChatId: string | number): string {
  const raw = String(rawChatId).trim();
  if (raw.startsWith("-")) {
    return `tg_${raw}`;
  }
  return toSafeEnvelopeId(raw, "tg");
}

function decodeTelegramChatId(channelId: string): string {
  const trimmed = channelId.trim();
  if (trimmed.startsWith("tg_-")) {
    return trimmed.slice(3);
  }
  return trimmed;
}

function truncateCallbackData(raw: string): string {
  let out = raw;
  while (Buffer.byteLength(out, "utf8") > TELEGRAM_CALLBACK_MAX_BYTES) {
    out = out.slice(0, -1);
  }
  return out;
}

export class TelegramChannelAdapter implements MessengerConnector {
  readonly provider = "telegram" as const;
  readonly mode: "webhook" | "polling";
  readonly signatureAlgorithm = DEFAULT_PROVIDER_METADATA.telegram.signatureAlgorithm;
  readonly signatureHeader = DEFAULT_PROVIDER_METADATA.telegram.signatureHeader;

  private readonly botToken: string;
  private readonly webhookSecretToken: string | undefined;
  private readonly apiBaseUrl: string;
  private readonly transport: MessengerHttpTransport;
  private readonly now: () => number;
  private readonly credentialFingerprint: string;
  private signatureVerified = false;
  private lastInboundAt: string | null = null;
  private lastOutboundAt: string | null = null;
  private lastError: string | null = null;
  private pollingActive = false;
  private nextUpdateOffset = 0;

  constructor(config: TelegramAdapterConfig) {
    const token = config.botToken.trim();
    if (!TELEGRAM_BOT_TOKEN_RE.test(token)) {
      throw new MessengerAdapterError(
        400,
        "invalid_telegram_bot_token",
        "Telegram bot token must match <digits>:<secret>",
      );
    }
    const mode = config.mode ?? "webhook";
    const secretToken = config.webhookSecretToken?.trim();
    if (secretToken !== undefined && secretToken.length > 0) {
      if (
        Buffer.byteLength(secretToken, "utf8") < MIN_CONNECTOR_SECRET_BYTES ||
        !TELEGRAM_SECRET_TOKEN_RE.test(secretToken)
      ) {
        throw new MessengerAdapterError(
          400,
          "invalid_telegram_webhook_secret",
          "Telegram webhookSecretToken must be 16-256 URL-safe characters",
        );
      }
    } else if (mode === "webhook") {
      throw new MessengerAdapterError(
        400,
        "missing_telegram_webhook_secret",
        "Telegram webhook mode requires webhookSecretToken",
      );
    }
    this.botToken = token;
    this.webhookSecretToken = secretToken && secretToken.length > 0 ? secretToken : undefined;
    this.mode = mode;
    this.apiBaseUrl = assertHttpsApiBaseUrl(
      config.apiBaseUrl ?? TELEGRAM_DEFAULT_API_BASE,
      "Telegram API base URL",
    );
    this.transport = config.transport ?? createDefaultMessengerTransport();
    this.now = config.now ?? Date.now;
    this.credentialFingerprint = computeCredentialFingerprint(token);
    if (
      typeof config.initialUpdateOffset === "number" &&
      Number.isInteger(config.initialUpdateOffset) &&
      config.initialUpdateOffset >= 0
    ) {
      this.nextUpdateOffset = config.initialUpdateOffset;
    }
  }

  getNextUpdateOffset(): number {
    return this.nextUpdateOffset;
  }

  setNextUpdateOffset(offset: number): void {
    if (Number.isInteger(offset) && offset >= 0) {
      this.nextUpdateOffset = offset;
    }
  }

  async testConnection(): Promise<{
    readonly ok: boolean;
    readonly accountLabel: string | null;
    readonly error?: string;
  }> {
    try {
      const response = await this.transport({
        url: `${this.apiBaseUrl}/bot${this.botToken}/getMe`,
        method: "GET",
        headers: {},
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok || parsed.ok !== true) {
        const desc =
          typeof parsed.description === "string" ? parsed.description : `http_${response.status}`;
        return {
          ok: false,
          accountLabel: null,
          error: sanitizeSecretError(desc, [this.botToken, this.webhookSecretToken]),
        };
      }
      const result = parsed.result as Record<string, unknown> | undefined;
      const username = typeof result?.username === "string" ? `@${result.username}` : null;
      return { ok: true, accountLabel: username ?? "Telegram Bot" };
    } catch (error) {
      return {
        ok: false,
        accountLabel: null,
        error: sanitizeSecretError(error instanceof Error ? error.message : String(error), [
          this.botToken,
          this.webhookSecretToken,
        ]),
      };
    }
  }

  verifyWebhookSignature(input: MessengerWebhookInput): boolean {
    if (!this.webhookSecretToken) return false;
    const headers = normalizeHeadersMap(input.headers);
    const provided = headers.get(this.signatureHeader);
    if (!provided) return false;
    const ok = constantTimeEqualUtf8(this.webhookSecretToken, provided);
    if (ok) {
      this.signatureVerified = true;
    }
    return ok;
  }

  normalizeInboundWebhook(input: MessengerWebhookInput): NormalizedInboundResult {
    if (!this.verifyWebhookSignature(input)) {
      this.lastError = "invalid_telegram_signature";
      throw new MessengerAdapterError(
        401,
        "invalid_connector_signature",
        "Telegram webhook secret token verification failed",
      );
    }
    const body = parseWebhookJsonBody(input.rawBody);
    return this.normalizeUpdateObject(body);
  }

  normalizeUpdateObject(update: Readonly<Record<string, unknown>>): NormalizedInboundResult {
    const updateId = typeof update.update_id === "number" ? update.update_id : undefined;
    const callbackQuery = update.callback_query as Record<string, unknown> | undefined;
    if (callbackQuery && typeof callbackQuery === "object") {
      const from = callbackQuery.from as Record<string, unknown> | undefined;
      if (from?.is_bot === true) {
        return { kind: "ignored", reason: "bot_sender_ignored", rawEventType: "callback_query" };
      }
      const message = callbackQuery.message as Record<string, unknown> | undefined;
      const chat = message?.chat as Record<string, unknown> | undefined;
      const data = typeof callbackQuery.data === "string" ? callbackQuery.data : "";
      const fromId = from?.id;
      const chatId = chat?.id;
      const callbackId = typeof callbackQuery.id === "string" ? callbackQuery.id : undefined;
      if (
        (typeof fromId !== "number" && typeof fromId !== "string") ||
        (typeof chatId !== "number" && typeof chatId !== "string") ||
        data.trim().length === 0
      ) {
        return {
          kind: "ignored",
          reason: "incomplete_callback_query",
          rawEventType: "callback_query",
        };
      }
      const mapped = extractActionCommandFromCallback(data);
      const channelId = encodeTelegramChannelId(chatId);
      const messageId = toSafeEnvelopeId(`tg_cb_${updateId ?? "0"}_${callbackId ?? "0"}`, "tg_cb");
      return {
        kind: "message",
        payload: {
          provider: "telegram",
          senderId: toSafeEnvelopeId(String(fromId), "tg_user"),
          channelId,
          messageId,
          text: mapped.text,
        },
        replyTarget: { channelId },
        ...(mapped.callbackActionId ? { callbackActionId: mapped.callbackActionId } : {}),
        rawEventType: "callback_query",
      };
    }

    const message = update.message as Record<string, unknown> | undefined;
    if (!message || typeof message !== "object") {
      return { kind: "ignored", reason: "unsupported_update_type", rawEventType: "update" };
    }
    const from = message.from as Record<string, unknown> | undefined;
    if (from?.is_bot === true) {
      return { kind: "ignored", reason: "bot_sender_ignored", rawEventType: "message" };
    }
    const chat = message.chat as Record<string, unknown> | undefined;
    const text = typeof message.text === "string" ? message.text : undefined;
    const fromId = from?.id;
    const chatId = chat?.id;
    const msgId = message.message_id;
    if (
      text === undefined ||
      (typeof fromId !== "number" && typeof fromId !== "string") ||
      (typeof chatId !== "number" && typeof chatId !== "string") ||
      (typeof msgId !== "number" && typeof msgId !== "string")
    ) {
      return { kind: "ignored", reason: "non_text_or_incomplete_message", rawEventType: "message" };
    }
    const channelId = encodeTelegramChannelId(chatId);
    const threadId =
      typeof message.message_thread_id === "number" ? String(message.message_thread_id) : undefined;
    return {
      kind: "message",
      payload: {
        provider: "telegram",
        senderId: toSafeEnvelopeId(String(fromId), "tg_user"),
        channelId,
        messageId: toSafeEnvelopeId(`tg_${updateId ?? "0"}_${msgId}`, "tg"),
        text,
      },
      replyTarget: {
        channelId,
        ...(threadId ? { threadId } : {}),
      },
      rawEventType: "message",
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
      chat_id: decodeTelegramChatId(normalized.channelId),
      text,
      disable_web_page_preview: true,
    };
    if (normalized.threadId && /^\d+$/.test(normalized.threadId)) {
      payload.message_thread_id = Number(normalized.threadId);
    }
    if (normalized.card?.buttons && normalized.card.buttons.length > 0) {
      payload.reply_markup = {
        inline_keyboard: [
          normalized.card.buttons.map((button) => ({
            text: button.label.slice(0, 64),
            callback_data: truncateCallbackData(`approve:${button.actionId}`),
          })),
        ],
      };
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
    const url = `${this.apiBaseUrl}/bot${this.botToken}/sendMessage`;
    try {
      const response = await this.transport({
        url,
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(payload),
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok || parsed.ok !== true) {
        const description =
          typeof parsed.description === "string"
            ? parsed.description
            : `Telegram API returned HTTP ${response.status}`;
        const safeError = sanitizeSecretError(description, [
          this.botToken,
          this.webhookSecretToken,
        ]);
        this.lastError = safeError;
        return {
          ok: false,
          provider: this.provider,
          channelId: request.channelId,
          externalMessageId: null,
          status: response.status,
          deliveredAt,
          errorCode: "telegram_api_error",
          errorMessage: safeError,
        };
      }
      const result = parsed.result as Record<string, unknown> | undefined;
      const messageId =
        typeof result?.message_id === "number" || typeof result?.message_id === "string"
          ? String(result.message_id)
          : null;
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
        [this.botToken, this.webhookSecretToken],
      );
      this.lastError = safeError;
      return {
        ok: false,
        provider: this.provider,
        channelId: request.channelId,
        externalMessageId: null,
        status: 502,
        deliveredAt,
        errorCode: "telegram_transport_error",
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

  async pollOnce(opts?: {
    readonly timeoutSec?: number;
    readonly limit?: number;
  }): Promise<TelegramPollResult> {
    this.pollingActive = true;
    const url = `${this.apiBaseUrl}/bot${this.botToken}/getUpdates`;
    try {
      const response = await this.transport({
        url,
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          offset: this.nextUpdateOffset,
          timeout: opts?.timeoutSec ?? 0,
          limit: opts?.limit ?? 50,
          allowed_updates: ["message", "callback_query"],
        }),
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok || parsed.ok !== true || !Array.isArray(parsed.result)) {
        const msg = sanitizeSecretError(
          typeof parsed.description === "string"
            ? parsed.description
            : `Telegram getUpdates failed (${response.status})`,
          [this.botToken, this.webhookSecretToken],
        );
        this.lastError = msg;
        throw new MessengerAdapterError(502, "telegram_poll_failed", msg);
      }
      const messages: Extract<NormalizedInboundResult, { readonly kind: "message" }>[] = [];
      for (const rawUpdate of parsed.result) {
        if (!rawUpdate || typeof rawUpdate !== "object") continue;
        const update = rawUpdate as Record<string, unknown>;
        if (typeof update.update_id === "number" && update.update_id >= this.nextUpdateOffset) {
          this.nextUpdateOffset = update.update_id + 1;
        }
        const normalized = this.normalizeUpdateObject(update);
        if (normalized.kind === "message") {
          messages.push(normalized);
        }
      }
      if (messages.length > 0) {
        this.lastInboundAt = new Date(this.now()).toISOString();
      }
      return {
        updatesFetched: parsed.result.length,
        nextOffset: this.nextUpdateOffset,
        messages,
      };
    } finally {
      this.pollingActive = false;
    }
  }

  recordInboundSuccess(atIso: string): void {
    this.lastInboundAt = atIso;
    this.lastError = null;
  }

  recordError(message: string): void {
    this.lastError = sanitizeSecretError(message, [this.botToken, this.webhookSecretToken]);
  }

  getPublicStatus(): MessengerAdapterStatus {
    return Object.freeze({
      provider: this.provider,
      configured: true,
      enabled: true,
      mode: this.mode,
      webhookPath: DEFAULT_PROVIDER_METADATA.telegram.webhookPath,
      signatureAlgorithm: this.signatureAlgorithm,
      signatureHeader: this.signatureHeader,
      signatureVerified: this.signatureVerified,
      hasCredentials: true,
      credentialFingerprint: this.credentialFingerprint,
      lastInboundAt: this.lastInboundAt,
      lastOutboundAt: this.lastOutboundAt,
      lastError: this.lastError,
      pollingActive: this.pollingActive,
    });
  }
}
