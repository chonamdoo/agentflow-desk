import { z } from "zod";
import {
  DEFAULT_PROVIDER_METADATA,
  MESSENGER_PROVIDERS,
  MessengerAdapterError,
  type MessengerAdapterStatus,
  type MessengerConnector,
  type MessengerHttpTransport,
  type MessengerProvider,
  type MessengerWebhookInput,
  type NormalizedInboundResult,
  type OutboundDeliveryRequest,
  type OutboundDeliveryResult,
} from "./connector-types";
import { type DiscordAdapterConfig, DiscordChannelAdapter } from "./discord-adapter";
import { type SlackAdapterConfig, SlackChannelAdapter } from "./slack-adapter";
import { type TelegramAdapterConfig, TelegramChannelAdapter } from "./telegram-adapter";
import { type WhatsAppAdapterConfig, WhatsAppChannelAdapter } from "./whatsapp-adapter";

export const ConfigureTelegramSchema = z
  .object({
    botToken: z.string().min(10).max(256),
    webhookSecretToken: z.string().min(16).max(256).optional(),
    apiBaseUrl: z.string().url().optional(),
    mode: z.enum(["webhook", "polling"]).optional(),
  })
  .strict();

export const ConfigureSlackSchema = z
  .object({
    botToken: z.string().min(16).max(256),
    signingSecret: z.string().min(16).max(256).optional(),
    appToken: z.string().min(16).max(256).optional(),
    apiBaseUrl: z.string().url().optional(),
    mode: z.enum(["webhook", "socket"]).optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    const mode = val.mode ?? (val.appToken && !val.signingSecret ? "socket" : "webhook");
    if (mode === "socket" && !val.appToken?.startsWith("xapp-")) {
      ctx.addIssue({
        code: "custom",
        path: ["appToken"],
        message: "Slack socket mode requires an xapp- appToken",
      });
    }
    if (mode === "webhook" && !val.signingSecret) {
      ctx.addIssue({
        code: "custom",
        path: ["signingSecret"],
        message: "Slack webhook mode requires signingSecret",
      });
    }
  });

export const ConfigureDiscordSchema = z
  .object({
    botToken: z.string().min(16).max(256),
    publicKeyHex: z
      .string()
      .regex(/^[0-9a-fA-F]{64}$/)
      .optional(),
    applicationId: z.string().min(1).max(64).optional(),
    apiBaseUrl: z.string().url().optional(),
    mode: z.enum(["webhook", "socket"]).optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    const mode = val.mode ?? (val.publicKeyHex ? "webhook" : "socket");
    if (mode === "webhook" && !val.publicKeyHex) {
      ctx.addIssue({
        code: "custom",
        path: ["publicKeyHex"],
        message: "Discord webhook mode requires 64-hex-character publicKeyHex",
      });
    }
  });

export const ConfigureWhatsAppSchema = z
  .object({
    accessToken: z.string().min(16).max(512),
    phoneNumberId: z.string().regex(/^\d{5,32}$/),
    appSecret: z.string().min(16).max(256),
    verifyToken: z.string().min(8).max(256).optional(),
    apiBaseUrl: z.string().url().optional(),
    apiVersion: z
      .string()
      .regex(/^v\d+\.\d+$/)
      .optional(),
  })
  .strict();

export type ConnectorConfigByProvider =
  | {
      readonly provider: "telegram";
      readonly config: Omit<TelegramAdapterConfig, "transport" | "now">;
    }
  | { readonly provider: "slack"; readonly config: Omit<SlackAdapterConfig, "transport" | "now"> }
  | {
      readonly provider: "discord";
      readonly config: Omit<DiscordAdapterConfig, "transport" | "now">;
    }
  | {
      readonly provider: "whatsapp";
      readonly config: Omit<WhatsAppAdapterConfig, "transport" | "now">;
    };

export interface ChannelConnectorEvent {
  readonly id: string;
  readonly provider: MessengerProvider;
  readonly direction: "inbound" | "outbound" | "config";
  readonly outcome: "ok" | "rejected" | "ignored" | "challenge";
  readonly detail: string;
  readonly at: string;
}

export interface MessengerConnectorRegistryOptions {
  readonly transport?: MessengerHttpTransport;
  readonly now?: () => number;
  readonly initialConnectors?: readonly MessengerConnector[];
}

const MAX_RECENT_EVENTS = 50;

export class MessengerConnectorRegistry {
  private readonly connectors = new Map<MessengerProvider, MessengerConnector>();
  private readonly transport: MessengerHttpTransport | undefined;
  private readonly now: () => number;
  private readonly events: ChannelConnectorEvent[] = [];
  private eventSeq = 0;

  constructor(opts: MessengerConnectorRegistryOptions = {}) {
    this.transport = opts.transport;
    this.now = opts.now ?? Date.now;
    for (const connector of opts.initialConnectors ?? []) {
      this.connectors.set(connector.provider, connector);
    }
  }

  register(connector: MessengerConnector): MessengerAdapterStatus {
    this.connectors.set(connector.provider, connector);
    this.recordEvent(connector.provider, "config", "ok", `Configured (${connector.mode})`);
    return connector.getPublicStatus();
  }

  configure(input: ConnectorConfigByProvider): MessengerAdapterStatus {
    const shared = {
      ...(this.transport ? { transport: this.transport } : {}),
      now: this.now,
    };
    let connector: MessengerConnector;
    if (input.provider === "telegram") {
      connector = new TelegramChannelAdapter({ ...input.config, ...shared });
    } else if (input.provider === "slack") {
      connector = new SlackChannelAdapter({ ...input.config, ...shared });
    } else if (input.provider === "discord") {
      connector = new DiscordChannelAdapter({ ...input.config, ...shared });
    } else {
      connector = new WhatsAppChannelAdapter({ ...input.config, ...shared });
    }
    return this.register(connector);
  }

  remove(provider: MessengerProvider): boolean {
    const removed = this.connectors.delete(provider);
    if (removed) {
      this.recordEvent(provider, "config", "ok", "Connector disconnected");
    }
    return removed;
  }

  get(provider: MessengerProvider): MessengerConnector | undefined {
    return this.connectors.get(provider);
  }

  require(provider: MessengerProvider): MessengerConnector {
    const connector = this.connectors.get(provider);
    if (!connector) {
      throw new MessengerAdapterError(
        403,
        "connector_not_configured",
        `Messenger connector is not configured: ${provider}`,
      );
    }
    return connector;
  }

  getStatus(provider: MessengerProvider): MessengerAdapterStatus {
    const existing = this.connectors.get(provider);
    if (existing) return existing.getPublicStatus();
    const meta = DEFAULT_PROVIDER_METADATA[provider];
    return Object.freeze({
      provider,
      configured: false,
      enabled: false,
      mode: meta.defaultMode,
      webhookPath: meta.webhookPath,
      signatureAlgorithm: meta.signatureAlgorithm,
      signatureHeader: meta.signatureHeader,
      signatureVerified: false,
      hasCredentials: false,
      credentialFingerprint: null,
      lastInboundAt: null,
      lastOutboundAt: null,
      lastError: null,
      pollingActive: false,
    });
  }

  listStatuses(): readonly MessengerAdapterStatus[] {
    return Object.freeze(MESSENGER_PROVIDERS.map((provider) => this.getStatus(provider)));
  }

  listRecentEvents(): readonly ChannelConnectorEvent[] {
    return Object.freeze([...this.events]);
  }

  normalizeSignedWebhook(
    provider: MessengerProvider,
    input: MessengerWebhookInput,
  ): NormalizedInboundResult {
    const connector = this.require(provider);
    try {
      const normalized = connector.normalizeInboundWebhook({
        ...input,
        nowMs: input.nowMs ?? this.now(),
      });
      if (normalized.kind === "challenge") {
        this.recordEvent(provider, "inbound", "challenge", "Webhook verification challenge");
      } else if (normalized.kind === "ignored") {
        this.recordEvent(provider, "inbound", "ignored", normalized.reason);
      } else {
        const atIso = new Date(this.now()).toISOString();
        connector.recordInboundSuccess(atIso);
        this.recordEvent(provider, "inbound", "ok", `Inbound ${normalized.rawEventType}`);
      }
      return normalized;
    } catch (error) {
      const code = error instanceof MessengerAdapterError ? error.code : "inbound_error";
      connector.recordError(code);
      this.recordEvent(provider, "inbound", "rejected", code);
      throw error;
    }
  }

  async sendMessage(
    provider: MessengerProvider,
    request: OutboundDeliveryRequest,
  ): Promise<OutboundDeliveryResult> {
    const connector = this.require(provider);
    const result = await connector.sendMessage(request);
    this.recordEvent(
      provider,
      "outbound",
      result.suppressed ? "ignored" : result.ok ? "ok" : "rejected",
      result.suppressed
        ? `Suppressed (${result.suppressionReason ?? "filtered"}) for ${request.channelId}`
        : result.ok
          ? `Delivered to ${request.channelId}`
          : (result.errorCode ?? `HTTP ${result.status}`),
    );
    return result;
  }

  recordEvent(
    provider: MessengerProvider,
    direction: ChannelConnectorEvent["direction"],
    outcome: ChannelConnectorEvent["outcome"],
    detail: string,
  ): void {
    this.eventSeq += 1;
    this.events.unshift(
      Object.freeze({
        id: `evt_${this.eventSeq}`,
        provider,
        direction,
        outcome,
        detail: detail.slice(0, 160),
        at: new Date(this.now()).toISOString(),
      }),
    );
    if (this.events.length > MAX_RECENT_EVENTS) {
      this.events.length = MAX_RECENT_EVENTS;
    }
  }
}
