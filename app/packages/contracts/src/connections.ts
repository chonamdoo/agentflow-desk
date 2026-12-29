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

const EXTERNAL_PAIRED_BOT_RESERVED_ID_SET = new Set(["owner", "all", "system"]);
const PKCE_CODE_VERIFIER_RE = /^[A-Za-z0-9\-._~]{43,128}$/;
const PKCE_CODE_CHALLENGE_S256_RE = /^[A-Za-z0-9_-]{43}$/;
const REMOTE_ID_RE = /^[A-Za-z0-9\-_.:]+$/;
const CONTROL_CHAR_RE = /\p{Cc}/u;

function unicodeLength(value: string): number {
  return Array.from(value).length;
}

function hasUniqueNormalizedIds(items: readonly string[]): boolean {
  const seen = new Set<string>();
  for (const item of items) {
    const key = item.trim().toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
  }
  return true;
}

function boundedTextSchema(maxChars: number) {
  return z
    .string()
    .min(1)
    .refine(
      (value) =>
        value.trim() === value &&
        !CONTROL_CHAR_RE.test(value) &&
        unicodeLength(value) <= maxChars,
      { message: `Text must be trimmed, control-free, and at most ${maxChars} characters` },
    );
}

const ExternalBotIdSchema = z
  .string()
  .min(2)
  .max(32)
  .regex(/^[a-z][a-z0-9_-]*$/)
  .refine((value) => !EXTERNAL_PAIRED_BOT_RESERVED_ID_SET.has(value), {
    message: "Reserved bot ID",
  });

const ExternalBotRoomIdSchema = z.string().min(1).max(128).regex(REMOTE_ID_RE);

const ExternalBotEndpointUrlSchema = z
  .string()
  .min(1)
  .max(512)
  .refine(
    (value) => {
      if (value.trim() !== value || CONTROL_CHAR_RE.test(value)) return false;
      try {
        const parsed = new URL(value);
        return (
          parsed.protocol === "https:" &&
          parsed.username === "" &&
          parsed.password === "" &&
          parsed.hostname.length > 0
        );
      } catch {
        return false;
      }
    },
    { message: "Endpoint URL must be HTTPS without embedded credentials" },
  );

const PkceCodeVerifierSchema = z.string().regex(PKCE_CODE_VERIFIER_RE);
const PkceCodeChallengeS256Schema = z.string().regex(PKCE_CODE_CHALLENGE_S256_RE);

export const McpConnectionsCapabilitiesSchema = z.strictObject({
  scopeModes: z
    .array(McpScopeModeSchema)
    .min(1)
    .refine(hasUniqueNormalizedIds, { message: "Duplicate MCP scope mode" }),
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
  fixedSecurityLocks: z
    .array(ExternalBotSecurityLockSchema)
    .min(1)
    .refine(hasUniqueNormalizedIds, { message: "Duplicate external bot security lock" }),
  oneClickRevoke: z.boolean(),
  catalog: z
    .array(ExternalBotCatalogCapabilitySchema)
    .superRefine((items, ctx) => {
      if (!hasUniqueNormalizedIds(items.map((item) => item.id))) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          message: "Duplicate external bot catalog id",
        });
      }
    }),
});
export type ExternalBotsCapabilities = z.infer<typeof ExternalBotsCapabilitiesSchema>;

export const REMOTE_RELAY_CONNECTION_STATES = [
  "disabled",
  "blocked_host_mode",
  "connecting",
  "connected",
  "reconnecting",
  "rejected",
  "stopped",
] as const;
export const RemoteRelayConnectionStateSchema = z.enum(REMOTE_RELAY_CONNECTION_STATES);
export type RemoteRelayConnectionState = z.infer<typeof RemoteRelayConnectionStateSchema>;

export const REMOTE_RELAY_DEFAULT_SCOPE = "mobile:readonly" as const;

export const RemoteRelayCapabilitiesSchema = z.strictObject({
  enabled: z.boolean(),
  connected: z.boolean(),
  state: RemoteRelayConnectionStateSchema,
  defaultScope: z.literal(REMOTE_RELAY_DEFAULT_SCOPE),
  readOnlyDefault: z.boolean(),
  optInDefaultOff: z.boolean(),
  requiresVerifiedSession: z.boolean(),
  activeSessions: z.number().int().nonnegative(),
  supportsHostMode: z.boolean(),
  krOnly: z.boolean(),
  lastErrorCode: z.string().min(1).optional(),
});
export type RemoteRelayCapabilities = z.infer<typeof RemoteRelayCapabilitiesSchema>;

export const ConnectionsCapabilitiesResponseSchema = z.strictObject({
  channels: z
    .array(ChannelCapabilitiesSchema)
    .min(1)
    .superRefine((items, ctx) => {
      if (!hasUniqueNormalizedIds(items.map((item) => item.id))) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          message: "Duplicate channel capability id",
        });
      }
    }),
  mcp: McpConnectionsCapabilitiesSchema,
  externalBots: ExternalBotsCapabilitiesSchema,
  remoteRelay: RemoteRelayCapabilitiesSchema.optional(),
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
    reason: boundedTextSchema(256),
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
  displayName: boundedTextSchema(64),
  role: boundedTextSchema(64),
  avatar: boundedTextSchema(128).nullable(),
  color: z.string().min(1).max(16).nullable(),
  providerId: z.string().min(1).max(64),
  endpointUrl: ExternalBotEndpointUrlSchema.nullable(),
  allowedRoomIds: z.array(ExternalBotRoomIdSchema).max(64),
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
  allowedRoomIds: z.array(ExternalBotRoomIdSchema).max(64).default([]),
  botId: ExternalBotIdSchema.optional(),
  codeChallengeS256: PkceCodeChallengeS256Schema.optional(),
  ttlMs: z.number().int().positive().max(86_400_000).optional(),
});
export type IssueExternalBotPairingCodeRequest = z.infer<
  typeof IssueExternalBotPairingCodeRequestSchema
>;

export const IssueExternalBotPairingCodeResponseSchema = z.strictObject({
  codeId: z.string().min(1),
  code: z.string().min(1).max(256),
  grantType: ExternalPairedBotGrantTypeSchema,
  targetBotId: ExternalBotIdSchema.nullable(),
  codeChallengeS256: PkceCodeChallengeS256Schema.nullable(),
  allowedRoomIds: z.array(ExternalBotRoomIdSchema).max(64),
  issuedAtMs: z.number().int().nonnegative(),
  expiresAtMs: z.number().int().nonnegative(),
});
export type IssueExternalBotPairingCodeResponse = z.infer<
  typeof IssueExternalBotPairingCodeResponseSchema
>;

const PairExternalBotCommonFields = {
  code: z.string().min(1).max(256),
  botId: ExternalBotIdSchema,
  displayName: boundedTextSchema(64),
  role: boundedTextSchema(64),
  avatar: boundedTextSchema(128).optional(),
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
  endpointUrl: ExternalBotEndpointUrlSchema.optional(),
};

export const PairExternalBotRequestSchema = z.discriminatedUnion("grantType", [
  z.strictObject({
    grantType: z.literal(EXTERNAL_PAIRED_BOT_GRANT_PAIRING),
    ...PairExternalBotCommonFields,
  }),
  z.strictObject({
    grantType: z.literal("authorization_code"),
    ...PairExternalBotCommonFields,
    codeVerifier: PkceCodeVerifierSchema,
    codeChallengeS256: PkceCodeChallengeS256Schema.optional(),
  }),
]);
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
