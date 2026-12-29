import { z } from "zod";

export const CONNECTION_CAPABILITY_CHANNEL_IDS = [
  "gmail",
  "imap",
  "telegram",
  "slack",
  "discord",
  "whatsapp",
  "x",
  "linkedin",
  "threads",
  "webhook",
  "personal_mail",
  "personal_calendar",
] as const;

export const ConnectionCapabilityChannelIdSchema = z.enum(CONNECTION_CAPABILITY_CHANNEL_IDS);
export type ConnectionCapabilityChannelId = z.infer<typeof ConnectionCapabilityChannelIdSchema>;

export const MCP_SCOPE_MODES = ["all_allowed_bots", "selected_bots_only"] as const;
export const McpScopeModeSchema = z.enum(MCP_SCOPE_MODES);
export type McpScopeMode = z.infer<typeof McpScopeModeSchema>;

export const EXTERNAL_BOT_FIXED_SECURITY_LOCKS = [
  "read_only",
  "no_tools",
  "no_host_access",
] as const;
export const ExternalBotSecurityLockSchema = z.enum(EXTERNAL_BOT_FIXED_SECURITY_LOCKS);
export type ExternalBotSecurityLock = z.infer<typeof ExternalBotSecurityLockSchema>;

export const ChannelCapabilitiesSchema = z.strictObject({
  id: ConnectionCapabilityChannelIdSchema,
  canReceive: z.boolean(),
  canDraft: z.boolean(),
  canSendAfterApproval: z.boolean(),
  supportsSmtp: z.boolean(),
  readOnlyMode: z.boolean(),
  requiresDesktopSetup: z.boolean(),
  supportsAutoIngest: z.boolean(),
});
export type ChannelCapabilities = z.infer<typeof ChannelCapabilitiesSchema>;

export const McpConnectionsCapabilitiesSchema = z.strictObject({
  scopeModes: z.array(McpScopeModeSchema),
  desktopOnlyInstall: z.boolean(),
});
export type McpConnectionsCapabilities = z.infer<typeof McpConnectionsCapabilitiesSchema>;

export const ExternalBotCatalogCapabilitySchema = z.strictObject({
  id: z.string().min(1).max(64),
  status: z.enum(["planned", "coming_soon", "available"]),
});
export type ExternalBotCatalogCapability = z.infer<typeof ExternalBotCatalogCapabilitySchema>;

export const ExternalBotsCapabilitiesSchema = z.strictObject({
  pairingSupported: z.boolean(),
  optInDefaultOff: z.boolean(),
  fixedSecurityLocks: z.array(ExternalBotSecurityLockSchema),
  oneClickRevoke: z.boolean(),
  catalog: z.array(ExternalBotCatalogCapabilitySchema),
});
export type ExternalBotsCapabilities = z.infer<typeof ExternalBotsCapabilitiesSchema>;

export const ConnectionsCapabilitiesResponseSchema = z.strictObject({
  channels: z.array(ChannelCapabilitiesSchema),
  mcp: McpConnectionsCapabilitiesSchema,
  externalBots: ExternalBotsCapabilitiesSchema,
});
export type ConnectionsCapabilitiesResponse = z.infer<typeof ConnectionsCapabilitiesResponseSchema>;

export const EXTERNAL_PAIRED_BOT_GRANT_PAIRING = "urn:nara:bot-pairing" as const;

export const EXTERNAL_PAIRED_BOT_GRANT_TYPES = [
  EXTERNAL_PAIRED_BOT_GRANT_PAIRING,
  "authorization_code",
  "refresh_token",
] as const;
export const ExternalPairedBotGrantTypeSchema = z.enum(EXTERNAL_PAIRED_BOT_GRANT_TYPES);
export type ExternalPairedBotGrantType = z.infer<typeof ExternalPairedBotGrantTypeSchema>;

export const EXTERNAL_PAIRED_BOT_STATUS_CODES = [
  "ready",
  "quota_cooldown",
  "subscription_suspended",
  "auth_expired",
  "revoked",
] as const;
export const ExternalPairedBotStatusCodeSchema = z.enum(EXTERNAL_PAIRED_BOT_STATUS_CODES);
export type ExternalPairedBotStatusCode = z.infer<typeof ExternalPairedBotStatusCodeSchema>;

export const ExternalPairedBotAvailabilitySchema = z.discriminatedUnion("status", [
  z.strictObject({ status: z.literal("ready") }),
  z.strictObject({
    status: z.literal("quota_cooldown"),
    resetsAtMs: z.number().int().nonnegative().nullable(),
  }),
  z.strictObject({
    status: z.literal("subscription_suspended"),
    reason: z.string().min(1).max(256),
  }),
  z.strictObject({ status: z.literal("auth_expired") }),
  z.strictObject({ status: z.literal("revoked") }),
]);
export type ExternalPairedBotAvailability = z.infer<typeof ExternalPairedBotAvailabilitySchema>;

export const ExternalPairedBotSecurityLocksSchema = z.strictObject({
  readOnly: z.literal(true),
  noTools: z.literal(true),
  noHostAccess: z.literal(true),
  writeMode: z.literal("read_only"),
  toolPolicy: z.literal("no_tools"),
  hostAccess: z.literal("no_host_access"),
});
export type ExternalPairedBotSecurityLocks = z.infer<typeof ExternalPairedBotSecurityLocksSchema>;

export const ExternalPairedBotSchema = z.strictObject({
  botId: z.string().min(2).max(32),
  displayName: z.string().min(1).max(64),
  role: z.string().min(1).max(64),
  avatar: z.string().min(1).max(128).nullable(),
  color: z.string().min(1).max(16).nullable(),
  providerId: z.string().min(1).max(64),
  endpointUrl: z.string().min(1).max(512).nullable(),
  allowedRoomIds: z.array(z.string().min(1).max(160)).max(64),
  pairingEpoch: z.number().int().positive(),
  status: z.enum(["active", "revoked"]),
  removed: z.boolean(),
  availability: ExternalPairedBotAvailabilitySchema,
  statusCode: ExternalPairedBotStatusCodeSchema,
  statusLabelKo: z.string().min(1),
  retryAfterMs: z.number().int().nonnegative().nullable(),
  resetsAtMs: z.number().int().nonnegative().nullable(),
  revokedAtMs: z.number().int().nonnegative().nullable(),
  createdAtMs: z.number().int().nonnegative().optional(),
  updatedAtMs: z.number().int().nonnegative().optional(),
  writeMode: z.literal("read_only"),
  toolPolicy: z.literal("no_tools"),
  hostAccess: z.literal("no_host_access"),
  securityLocks: ExternalPairedBotSecurityLocksSchema,
});
export type ExternalPairedBot = z.infer<typeof ExternalPairedBotSchema>;

export const ExternalPairedBotsListResponseSchema = z.strictObject({
  bots: z.array(ExternalPairedBotSchema),
});
export type ExternalPairedBotsListResponse = z.infer<typeof ExternalPairedBotsListResponseSchema>;

export const IssueExternalBotPairingCodeRequestSchema = z.strictObject({
  allowedRoomIds: z.array(z.string().min(1).max(160)).max(64).default([]),
  botId: z.string().min(2).max(32).optional(),
  codeChallengeS256: z.string().length(43).optional(),
  ttlMs: z.number().int().positive().max(86_400_000).optional(),
});
export type IssueExternalBotPairingCodeRequest = z.infer<
  typeof IssueExternalBotPairingCodeRequestSchema
>;

export const IssueExternalBotPairingCodeResponseSchema = z.strictObject({
  codeId: z.string().min(1),
  code: z.string().min(1).max(256),
  grantType: ExternalPairedBotGrantTypeSchema,
  targetBotId: z.string().min(2).max(32).nullable(),
  codeChallengeS256: z.string().length(43).nullable(),
  allowedRoomIds: z.array(z.string().min(1).max(160)).max(64),
  issuedAtMs: z.number().int().nonnegative(),
  expiresAtMs: z.number().int().nonnegative(),
});
export type IssueExternalBotPairingCodeResponse = z.infer<
  typeof IssueExternalBotPairingCodeResponseSchema
>;

export const PairExternalBotRequestSchema = z.strictObject({
  grantType: z.literal(EXTERNAL_PAIRED_BOT_GRANT_PAIRING),
  code: z.string().min(1).max(256),
  botId: z
    .string()
    .min(2)
    .max(32)
    .regex(/^[a-z][a-z0-9_-]*$/),
  displayName: z.string().min(1).max(64),
  role: z.string().min(1).max(64),
  avatar: z.string().min(1).max(128).optional(),
  color: z
    .string()
    .regex(/^#[0-9a-fA-F]{6}$/)
    .optional(),
  providerId: z
    .string()
    .min(1)
    .max(64)
    .regex(/^[a-z0-9_-]+$/)
    .optional(),
  endpointUrl: z.string().min(1).max(512).optional(),
});
export type PairExternalBotRequest = z.infer<typeof PairExternalBotRequestSchema>;

export const PairExternalBotResponseSchema = z.strictObject({
  botId: z.string().min(2).max(32),
  pairingEpoch: z.number().int().positive(),
  tokenFamilyId: z.string().min(1),
  accessToken: z.string().min(1),
  accessExpiresAtMs: z.number().int().nonnegative(),
  refreshToken: z.string().min(1),
  refreshExpiresAtMs: z.number().int().nonnegative(),
  writeMode: z.literal("read_only"),
  toolPolicy: z.literal("no_tools"),
  hostAccess: z.literal("no_host_access"),
  securityLocks: ExternalPairedBotSecurityLocksSchema,
});
export type PairExternalBotResponse = z.infer<typeof PairExternalBotResponseSchema>;

export const RevokeExternalBotResponseSchema = z.strictObject({
  bot: ExternalPairedBotSchema,
});
export type RevokeExternalBotResponse = z.infer<typeof RevokeExternalBotResponseSchema>;
