import { createPublicKey, verify as cryptoVerify, type KeyObject } from "node:crypto";
import type { ChannelActionTicket } from "./action-tickets";
import {
  assertHttpsApiBaseUrl,
  assertSafeOutboundContent,
  buildActionTicketCard,
  computeCredentialFingerprint,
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

const DISCORD_DEFAULT_API_BASE = "https://discord.com/api/v10";
const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");
const HEX_64_RE = /^[0-9a-fA-F]{64}$/;
const HEX_128_RE = /^[0-9a-fA-F]{128}$/;

export interface DiscordAdapterConfig {
  readonly botToken: string;
  readonly publicKeyHex?: string;
  readonly applicationId?: string;
  readonly apiBaseUrl?: string;
  readonly mode?: "webhook" | "socket";
  readonly intents?: number;
  readonly maxSkewSeconds?: number;
  readonly transport?: MessengerHttpTransport;
  readonly now?: () => number;
}

function buildEd25519PublicKey(publicKeyHex: string): KeyObject {
  const trimmed = publicKeyHex.trim();
  if (!HEX_64_RE.test(trimmed)) {
    throw new MessengerAdapterError(
      400,
      "invalid_discord_public_key",
      "Discord publicKeyHex must be 64 hexadecimal characters (32-byte Ed25519 key)",
    );
  }
  const der = Buffer.concat([ED25519_SPKI_PREFIX, Buffer.from(trimmed, "hex")]);
  return createPublicKey({ key: der, format: "der", type: "spki" });
}

function extractDiscordUserId(body: Readonly<Record<string, unknown>>): string | undefined {
  const member = body.member as Record<string, unknown> | undefined;
  const memberUser = member?.user as Record<string, unknown> | undefined;
  if (typeof memberUser?.id === "string") return memberUser.id;
  const user = body.user as Record<string, unknown> | undefined;
  if (typeof user?.id === "string") return user.id;
  return undefined;
}

function formatDiscordSlashCommand(data: Readonly<Record<string, unknown>>): string | null {
  const name = typeof data.name === "string" ? data.name.trim().toLowerCase() : "";
  if (!name) return null;
  const options = Array.isArray(data.options)
    ? (data.options as Array<Record<string, unknown>>)
    : [];
  const parts = [`/${name}`];
  for (const opt of options) {
    if (
      typeof opt.value === "string" ||
      typeof opt.value === "number" ||
      typeof opt.value === "boolean"
    ) {
      parts.push(String(opt.value));
    }
  }
  return parts.join(" ");
}

export class DiscordChannelAdapter implements MessengerConnector {
  readonly provider = "discord" as const;
  readonly mode: "webhook" | "socket";
  readonly signatureAlgorithm = DEFAULT_PROVIDER_METADATA.discord.signatureAlgorithm;
  readonly signatureHeader = DEFAULT_PROVIDER_METADATA.discord.signatureHeader;

  private readonly botToken: string;
  private readonly publicKey: KeyObject | undefined;
  private readonly apiBaseUrl: string;
  private readonly intents: number;
  private readonly maxSkewSeconds: number;
  private readonly transport: MessengerHttpTransport;
  private readonly now: () => number;
  private readonly credentialFingerprint: string;
  private signatureVerified = false;
  private lastInboundAt: string | null = null;
  private lastOutboundAt: string | null = null;
  private lastError: string | null = null;

  constructor(config: DiscordAdapterConfig) {
    const botToken = config.botToken.trim();
    if (botToken.length < 16 || /\s/.test(botToken)) {
      throw new MessengerAdapterError(
        400,
        "invalid_discord_bot_token",
        "Discord bot token must be at least 16 non-whitespace characters",
      );
    }
    const mode = config.mode ?? (config.publicKeyHex ? "webhook" : "socket");
    const rawKey = config.publicKeyHex?.trim();
    if (rawKey && rawKey.length > 0) {
      this.publicKey = buildEd25519PublicKey(rawKey);
    } else if (mode === "webhook") {
      throw new MessengerAdapterError(
        400,
        "invalid_discord_public_key",
        "Discord webhook mode requires 64-hex-character Ed25519 publicKeyHex",
      );
    } else {
      this.publicKey = undefined;
    }
    this.botToken = botToken;
    this.mode = mode;
    this.intents = config.intents ?? (1 << 9) | (1 << 12) | (1 << 15);
    this.apiBaseUrl = assertHttpsApiBaseUrl(
      config.apiBaseUrl ?? DISCORD_DEFAULT_API_BASE,
      "Discord API base URL",
    );
    this.maxSkewSeconds = config.maxSkewSeconds ?? DEFAULT_MAX_WEBHOOK_SKEW_SECONDS;
    this.transport = config.transport ?? createDefaultMessengerTransport();
    this.now = config.now ?? Date.now;
    this.credentialFingerprint = computeCredentialFingerprint(botToken);
  }

  getGatewayIntents(): number {
    return this.intents;
  }

  getBotTokenForGateway(): string {
    return this.botToken;
  }

  verifyWebhookSignature(input: MessengerWebhookInput): boolean {
    if (!this.publicKey) return false;
    const headers = normalizeHeadersMap(input.headers);
    const sigHex = headers.get(this.signatureHeader);
    const timestamp = headers.get("x-signature-timestamp");
    if (!sigHex || !HEX_128_RE.test(sigHex) || !timestamp || !/^\d{1,12}$/.test(timestamp)) {
      return false;
    }
    const tsSec = Number(timestamp);
    const nowMs = input.nowMs ?? this.now();
    if (!isTimestampWithinWindow(tsSec, nowMs, this.maxSkewSeconds)) {
      return false;
    }
    const message = Buffer.concat([Buffer.from(timestamp, "utf8"), input.rawBody]);
    const signature = Buffer.from(sigHex, "hex");
    try {
      const ok = cryptoVerify(null, message, this.publicKey, signature);
      if (ok) {
        this.signatureVerified = true;
      }
      return ok;
    } catch {
      return false;
    }
  }

  normalizeInboundWebhook(input: MessengerWebhookInput): NormalizedInboundResult {
    if (!this.verifyWebhookSignature(input)) {
      this.lastError = "invalid_discord_signature";
      throw new MessengerAdapterError(
        401,
        "invalid_connector_signature",
        "Discord Ed25519 interaction signature verification failed",
      );
    }
    const body = parseWebhookJsonBody(input.rawBody);
    return this.normalizeInteractionObject(body);
  }

  normalizeInteractionObject(body: Readonly<Record<string, unknown>>): NormalizedInboundResult {
    const interactionType = typeof body.type === "number" ? body.type : -1;
    if (interactionType === 1) {
      return {
        kind: "challenge",
        responseStatus: 200,
        responseBody: { type: 1 },
      };
    }

    const userId = extractDiscordUserId(body);
    const channelId = typeof body.channel_id === "string" ? body.channel_id : undefined;
    const interactionId = typeof body.id === "string" ? body.id : undefined;
    const data = body.data as Record<string, unknown> | undefined;
    if (!userId || !channelId || !interactionId || !data) {
      return {
        kind: "ignored",
        reason: "incomplete_discord_interaction",
        rawEventType: `interaction_${interactionType}`,
      };
    }

    if (interactionType === 2) {
      const commandText = formatDiscordSlashCommand(data);
      if (!commandText) {
        return {
          kind: "ignored",
          reason: "empty_slash_command",
          rawEventType: "application_command",
        };
      }
      const safeChannel = toSafeEnvelopeId(channelId, "dc_ch");
      return {
        kind: "message",
        payload: {
          provider: "discord",
          senderId: toSafeEnvelopeId(userId, "dc_u"),
          channelId: safeChannel,
          messageId: toSafeEnvelopeId(`dc_${interactionId}`, "dc"),
          text: commandText,
        },
        replyTarget: { channelId: safeChannel },
        rawEventType: "application_command",
      };
    }

    if (interactionType === 3) {
      const customId = typeof data.custom_id === "string" ? data.custom_id : "";
      if (customId.trim().length === 0) {
        return {
          kind: "ignored",
          reason: "missing_component_custom_id",
          rawEventType: "message_component",
        };
      }
      const mapped = extractActionCommandFromCallback(customId);
      const safeChannel = toSafeEnvelopeId(channelId, "dc_ch");
      return {
        kind: "message",
        payload: {
          provider: "discord",
          senderId: toSafeEnvelopeId(userId, "dc_u"),
          channelId: safeChannel,
          messageId: toSafeEnvelopeId(`dc_btn_${interactionId}`, "dc_btn"),
          text: mapped.text,
        },
        replyTarget: { channelId: safeChannel },
        ...(mapped.callbackActionId ? { callbackActionId: mapped.callbackActionId } : {}),
        rawEventType: "message_component",
      };
    }

    return {
      kind: "ignored",
      reason: `unsupported_interaction_type:${interactionType}`,
      rawEventType: `interaction_${interactionType}`,
    };
  }

  normalizeGatewayDispatch(frame: Readonly<Record<string, unknown>>): NormalizedInboundResult {
    const eventName = typeof frame.t === "string" ? frame.t : "";
    const d = frame.d as Record<string, unknown> | undefined;
    if (eventName === "INTERACTION_CREATE") {
      if (!d || typeof d !== "object") {
        return {
          kind: "ignored",
          reason: "incomplete_discord_interaction",
          rawEventType: "INTERACTION_CREATE",
        };
      }
      return this.normalizeInteractionObject(d);
    }
    if (eventName !== "MESSAGE_CREATE") {
      return {
        kind: "ignored",
        reason: `unsupported_gateway_event:${eventName || "unknown"}`,
        rawEventType: eventName || "unknown",
      };
    }
    const author = d?.author as Record<string, unknown> | undefined;
    if (author?.bot === true) {
      return { kind: "ignored", reason: "bot_sender_ignored", rawEventType: "MESSAGE_CREATE" };
    }
    const userId = typeof author?.id === "string" ? author.id : undefined;
    const channelId = typeof d?.channel_id === "string" ? d.channel_id : undefined;
    const messageId = typeof d?.id === "string" ? d.id : undefined;
    const content = typeof d?.content === "string" ? d.content : undefined;
    if (!userId || !channelId || !messageId || content === undefined) {
      return {
        kind: "ignored",
        reason: "incomplete_gateway_message",
        rawEventType: "MESSAGE_CREATE",
      };
    }
    const safeChannel = toSafeEnvelopeId(channelId, "dc_ch");
    return {
      kind: "message",
      payload: {
        provider: "discord",
        senderId: toSafeEnvelopeId(userId, "dc_u"),
        channelId: safeChannel,
        messageId: toSafeEnvelopeId(`dc_gw_${messageId}`, "dc_gw"),
        text: content,
      },
      replyTarget: { channelId: safeChannel },
      rawEventType: "MESSAGE_CREATE",
    };
  }

  async getGatewayBot(): Promise<{ readonly url: string; readonly shards?: number }> {
    const response = await this.transport({
      url: `${this.apiBaseUrl}/gateway/bot`,
      method: "GET",
      headers: {
        authorization: `Bot ${this.botToken}`,
      },
    });
    const parsed = response.bodyText
      ? (JSON.parse(response.bodyText) as Record<string, unknown>)
      : {};
    if (!response.ok || typeof parsed.url !== "string" || !parsed.url) {
      const msg =
        typeof parsed.message === "string"
          ? parsed.message
          : `Discord /gateway/bot failed (${response.status})`;
      const safeError = sanitizeSecretError(msg, [this.botToken]);
      this.lastError = safeError;
      throw new MessengerAdapterError(502, "discord_gateway_open_failed", safeError);
    }
    return {
      url: parsed.url,
      ...(typeof parsed.shards === "number" ? { shards: parsed.shards } : {}),
    };
  }

  async testConnection(): Promise<{
    readonly ok: boolean;
    readonly accountLabel: string | null;
    readonly error?: string;
  }> {
    try {
      const response = await this.transport({
        url: `${this.apiBaseUrl}/users/@me`,
        method: "GET",
        headers: {
          authorization: `Bot ${this.botToken}`,
        },
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok) {
        const msg = typeof parsed.message === "string" ? parsed.message : `http_${response.status}`;
        return {
          ok: false,
          accountLabel: null,
          error: sanitizeSecretError(msg, [this.botToken]),
        };
      }
      const username = typeof parsed.username === "string" ? parsed.username : null;
      return { ok: true, accountLabel: username ?? "Discord Bot" };
    } catch (error) {
      return {
        ok: false,
        accountLabel: null,
        error: sanitizeSecretError(error instanceof Error ? error.message : String(error), [
          this.botToken,
        ]),
      };
    }
  }

  formatOutboundPayload(request: OutboundDeliveryRequest): Readonly<Record<string, unknown>> {
    const normalized = resolveDeliverableOutboundRequest(request);
    return this.formatNormalizedOutboundPayload(normalized);
  }

  private formatNormalizedOutboundPayload(
    normalized: OutboundDeliveryRequest,
  ): Readonly<Record<string, unknown>> {
    if (!normalized.card) {
      return Object.freeze({
        content: (normalized.text ?? "").slice(0, 2_000),
        allowed_mentions: { parse: [] },
      });
    }
    const fields: Array<{
      readonly name: string;
      readonly value: string;
      readonly inline: boolean;
    }> = [];
    if (normalized.card.project) {
      fields.push({ name: "Project", value: normalized.card.project, inline: true });
    }
    if (normalized.card.run) {
      fields.push({ name: "Run", value: normalized.card.run, inline: true });
    }
    if (normalized.card.riskLabel) {
      fields.push({ name: "Risk", value: normalized.card.riskLabel, inline: true });
    }
    const embed: Record<string, unknown> = {
      title: normalized.card.title.slice(0, 256),
      description: normalized.card.body.slice(0, 4_096),
      color: 0x2563eb,
      ...(fields.length > 0 ? { fields } : {}),
      ...(normalized.card.expiresAt
        ? { footer: { text: `Expires ${normalized.card.expiresAt}` } }
        : {}),
    };
    const payload: Record<string, unknown> = {
      content: renderCardFallbackText(normalized.card).slice(0, 2_000),
      embeds: [embed],
      allowed_mentions: { parse: [] },
    };
    if (normalized.card.buttons && normalized.card.buttons.length > 0) {
      payload.components = [
        {
          type: 1,
          components: normalized.card.buttons.slice(0, 5).map((button) => ({
            type: 2,
            style: button.style === "danger" ? 4 : button.style === "secondary" ? 2 : 1,
            label: button.label.slice(0, 80),
            custom_id: `approve:${button.actionId}`.slice(0, 100),
          })),
        },
      ];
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
    const targetChannel = encodeURIComponent(request.channelId);
    try {
      const response = await this.transport({
        url: `${this.apiBaseUrl}/channels/${targetChannel}/messages`,
        method: "POST",
        headers: {
          "content-type": "application/json",
          authorization: `Bot ${this.botToken}`,
        },
        body: JSON.stringify(payload),
      });
      const parsed = response.bodyText
        ? (JSON.parse(response.bodyText) as Record<string, unknown>)
        : {};
      if (!response.ok) {
        const message =
          typeof parsed.message === "string"
            ? parsed.message
            : `Discord API returned HTTP ${response.status}`;
        const safeError = sanitizeSecretError(message, [this.botToken]);
        this.lastError = safeError;
        return {
          ok: false,
          provider: this.provider,
          channelId: request.channelId,
          externalMessageId: null,
          status: response.status,
          deliveredAt,
          errorCode: "discord_api_error",
          errorMessage: safeError,
        };
      }
      const messageId = typeof parsed.id === "string" ? parsed.id : null;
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
        [this.botToken],
      );
      this.lastError = safeError;
      return {
        ok: false,
        provider: this.provider,
        channelId: request.channelId,
        externalMessageId: null,
        status: 502,
        deliveredAt,
        errorCode: "discord_transport_error",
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
    this.lastError = sanitizeSecretError(message, [this.botToken]);
  }

  getPublicStatus(): MessengerAdapterStatus {
    return Object.freeze({
      provider: this.provider,
      configured: true,
      enabled: true,
      mode: this.mode,
      webhookPath: DEFAULT_PROVIDER_METADATA.discord.webhookPath,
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
