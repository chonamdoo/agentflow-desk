import { z } from "zod";
import { Sha256HexSchema } from "./bots/schemas";
import { sha256HexUtf8 } from "./evidence-sha256";

export const EXTERNAL_CONNECTOR_KINDS = [
  "slack",
  "telegram",
  "discord",
  "whatsapp",
  "gmail",
  "imap_smtp",
  "x",
  "threads",
  "linkedin",
] as const;

export const ExternalConnectorKindSchema = z.enum(EXTERNAL_CONNECTOR_KINDS);
export type ExternalConnectorKind = z.infer<typeof ExternalConnectorKindSchema>;

export const MESSENGER_PROVIDERS = ["telegram", "slack", "discord", "whatsapp"] as const;

export const MessengerProviderSchema = z.enum(MESSENGER_PROVIDERS);
export type MessengerProvider = z.infer<typeof MessengerProviderSchema>;

export const MESSENGER_ADAPTER_MODES = ["webhook", "polling", "socket"] as const;

export const MessengerAdapterModeSchema = z.enum(MESSENGER_ADAPTER_MODES);
export type MessengerAdapterMode = z.infer<typeof MessengerAdapterModeSchema>;

export const MessengerAdapterStatusSchema = z.object({
  provider: MessengerProviderSchema,
  connectorId: z.string().min(1).nullable(),
  configured: z.boolean(),
  enabled: z.boolean(),
  mode: MessengerAdapterModeSchema,
  webhookPath: z.string().min(1),
  signatureAlgorithm: z.string().min(1),
  signatureHeader: z.string().min(1),
  signatureVerified: z.boolean(),
  hasCredentials: z.boolean(),
  credentialFingerprint: z.string().nullable(),
  lastInboundAt: z.string().nullable(),
  lastOutboundAt: z.string().nullable(),
  lastError: z.string().nullable(),
  pollingActive: z.boolean(),
});
export type MessengerAdapterStatus = z.infer<typeof MessengerAdapterStatusSchema>;

export const CONNECTOR_TRANSPORT_MODES = [
  "socket",
  "polling",
  "webhook",
  "oauth_polling",
  "imap_smtp",
  "oauth_rest",
] as const;

export const ConnectorTransportModeSchema = z.enum(CONNECTOR_TRANSPORT_MODES);
export type ConnectorTransportMode = z.infer<typeof ConnectorTransportModeSchema>;

export const EXTERNAL_CONNECTOR_STATES = [
  "connected",
  "reconnecting",
  "paused",
  "disconnected",
  "error",
] as const;

export const ExternalConnectorStateSchema = z.enum(EXTERNAL_CONNECTOR_STATES);
export type ExternalConnectorState = z.infer<typeof ExternalConnectorStateSchema>;

export const BOT_CHANNEL_BINDING_MODES = [
  "read_only",
  "draft_only",
  "owner_chat",
  "send_with_approval",
] as const;

export const BotChannelBindingModeSchema = z.enum(BOT_CHANNEL_BINDING_MODES);
export type BotChannelBindingMode = z.infer<typeof BotChannelBindingModeSchema>;

export const ChannelAllowlistRuleSchema = z
  .object({
    allowlistedSenders: z.array(z.string().min(1).max(160)).max(200).default([]),
    allowlistedChannels: z.array(z.string().min(1).max(160)).max(200).default([]),
    ownerOnlyChat: z.boolean().default(true),
  })
  .strict();
export type ChannelAllowlistRule = z.infer<typeof ChannelAllowlistRuleSchema>;

export const ChannelAllowlistRuleInputSchema = z
  .object({
    allowlistedSenders: z.array(z.string().min(1).max(160)).max(200).default([]),
    allowlistedChannels: z.array(z.string().min(1).max(160)).max(200).default([]),
    ownerOnlyChat: z.boolean().optional(),
  })
  .strict();
export type ChannelAllowlistRuleInput = z.infer<typeof ChannelAllowlistRuleInputSchema>;

export const ExternalConnectorStatusSchema = z
  .object({
    id: z.string().min(1).max(128),
    kind: ExternalConnectorKindSchema,
    label: z.string().min(1).max(128),
    transportMode: ConnectorTransportModeSchema,
    state: ExternalConnectorStateSchema,
    hasCredentials: z.boolean(),
    credentialFingerprint: z.string().nullable(),
    accountLabel: z.string().nullable(),
    scopes: z.array(z.string()),
    allowlist: ChannelAllowlistRuleSchema,
    autoReceive: z.boolean().nullable().optional(),
    pollingActive: z.boolean().nullable().optional(),
    boundBotCount: z.number().int().nonnegative(),
    lastInboundAt: z.string().nullable(),
    lastOutboundAt: z.string().nullable(),
    lastError: z.string().nullable(),
    updatedAt: z.string(),
  })
  .strict();
export type ExternalConnectorStatus = z.infer<typeof ExternalConnectorStatusSchema>;

export const BotChannelBindingSchema = z
  .object({
    botId: z.string().min(1).max(128),
    connectorId: z.string().min(1).max(128),
    kind: ExternalConnectorKindSchema.optional(),
    label: z.string().optional(),
    mode: BotChannelBindingModeSchema,
    ownerOnlyChat: z.boolean(),
    allowlist: ChannelAllowlistRuleSchema,
    createdAt: z.string(),
    updatedAt: z.string(),
  })
  .strict();
export type BotChannelBinding = z.infer<typeof BotChannelBindingSchema>;

export const OutboundSendPreviewInputSchema = z
  .object({
    connectorId: z.string().min(1).max(128),
    kind: ExternalConnectorKindSchema,
    accountLabel: z.string().min(1).max(256),
    recipientsOrTarget: z.array(z.string().min(1).max(320)).min(1).max(50),
    subject: z.string().max(512).optional(),
    bodyPreview: z.string().min(1).max(8_192),
    attachmentCount: z.number().int().nonnegative().max(32).default(0),
    attachmentSha256s: z.array(Sha256HexSchema).max(32).default([]),
    threadId: z.string().min(1).max(256).optional(),
  })
  .strict();
export type OutboundSendPreviewInput = z.infer<typeof OutboundSendPreviewInputSchema>;

export const OutboundSendPreviewSchema = OutboundSendPreviewInputSchema.extend({
  payloadSha256: Sha256HexSchema,
}).strict();
export type OutboundSendPreview = z.infer<typeof OutboundSendPreviewSchema>;

export const OutboundSendDeliverySchema = z.object({
  state: z.enum(["sent", "not_sent", "unknown"]),
});
export type OutboundSendDelivery = z.infer<typeof OutboundSendDeliverySchema>;

export function computeOutboundSendPayloadSha256(input: OutboundSendPreviewInput): string {
  const canonical = JSON.stringify([
    input.connectorId,
    input.kind,
    input.accountLabel,
    input.recipientsOrTarget,
    input.subject ?? null,
    input.bodyPreview,
    input.attachmentSha256s,
    input.threadId ?? null,
  ]);
  return sha256HexUtf8(canonical);
}

export function buildOutboundSendPreview(input: OutboundSendPreviewInput): OutboundSendPreview {
  const parsed = OutboundSendPreviewInputSchema.parse(input);
  return OutboundSendPreviewSchema.parse({
    ...parsed,
    payloadSha256: computeOutboundSendPayloadSha256(parsed),
  });
}
