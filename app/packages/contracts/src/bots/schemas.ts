import { z } from "zod";

export const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
export const GIT_COMMIT_HEX_RE = /^[0-9a-f]{40}$/;
export const BOT_SLUG_RE = /^[a-z0-9][a-z0-9-]{1,30}$/;

export const Sha256HexSchema = z.string().regex(SHA256_HEX_RE);
export const GitCommitHexSchema = z.string().regex(GIT_COMMIT_HEX_RE);
export const BotSlugSchema = z.string().regex(BOT_SLUG_RE);

export const HarnessIdSchema = z.enum([
  "claude-code",
  "codex",
  "gemini",
  "grok",
  "ollama",
  "lmstudio",
  "acp",
]);
export type HarnessId = z.infer<typeof HarnessIdSchema>;

export const ProviderAuthModeSchema = z.enum(["host_cli_login", "vault_ref", "none"]);
export type ProviderAuthMode = z.infer<typeof ProviderAuthModeSchema>;

export const ProviderBindingSchema = z
  .object({
    bindingId: z.string().min(1).max(128),
    harness: HarnessIdSchema,
    model: z.string().min(1).max(128),
    authMode: ProviderAuthModeSchema,
    vaultRef: z.string().min(1).max(256).nullable().default(null),
    endpoint: z.string().url().max(512).nullable().default(null),
  })
  .strict()
  .superRefine((val, ctx) => {
    const needsVault = val.authMode === "vault_ref";
    const hasVault = val.vaultRef !== null;
    if (needsVault !== hasVault) {
      ctx.addIssue({
        code: "custom",
        path: ["vaultRef"],
        message: "vaultRef must be non-null if and only if authMode is vault_ref",
      });
    }
  });
export type ProviderBinding = z.infer<typeof ProviderBindingSchema>;

export const BotKindSchema = z.enum(["primary", "specialist", "ephemeral"]);
export type BotKind = z.infer<typeof BotKindSchema>;

export const BotStateSchema = z.enum(["active", "paused", "estopped", "archived"]);
export type BotState = z.infer<typeof BotStateSchema>;

export const AutonomyLevelSchema = z.number().int().min(0).max(3);
export type AutonomyLevel = 0 | 1 | 2 | 3;

export const ExecTierSchema = z.union([z.literal(1), z.literal(2)]);
export type ExecTier = z.infer<typeof ExecTierSchema>;

export const BotRecordSchema = z
  .object({
    botId: z.string().min(1).max(128),
    slug: BotSlugSchema,
    displayName: z.string().min(1).max(120),
    kind: BotKindSchema,
    role: z.string().min(1).max(400),
    soulSha256: Sha256HexSchema,
    autonomyLevel: AutonomyLevelSchema,
    execTier: ExecTierSchema,
    bindingId: z.string().min(1).max(128),
    policyEpoch: z.number().int().min(1),
    state: BotStateSchema,
    parentBotId: z.string().min(1).max(128).nullable(),
    expiresAt: z.number().int().positive().nullable(),
    createdAt: z.number().int().nonnegative(),
    updatedAt: z.number().int().nonnegative(),
  })
  .strict()
  .superRefine((val, ctx) => {
    const isEphemeral = val.kind === "ephemeral";
    const hasEphemeralMeta = val.parentBotId !== null && val.expiresAt !== null;
    if (isEphemeral !== hasEphemeralMeta) {
      ctx.addIssue({
        code: "custom",
        path: ["parentBotId"],
        message:
          "ephemeral bots require both parentBotId and expiresAt; non-ephemeral must omit them",
      });
    }
  });
export type BotRecord = z.infer<typeof BotRecordSchema>;

export const BotCapabilitySchema = z
  .object({
    botId: z.string().min(1).max(128),
    capability: z.string().min(1).max(128),
    scopeJson: z.string().min(2).max(16384),
  })
  .strict();
export type BotCapability = z.infer<typeof BotCapabilitySchema>;

export const BotConnectionSchema = z
  .object({
    botId: z.string().min(1).max(128),
    connectorId: z.string().min(1).max(128),
    toolManifestSha256: Sha256HexSchema,
    verifiedReadOnly: z.boolean(),
    vaultRef: z.string().min(1).max(256).nullable(),
  })
  .strict();
export type BotConnection = z.infer<typeof BotConnectionSchema>;

export const BotSkillSchema = z
  .object({
    botId: z.string().min(1).max(128),
    skillId: z.string().min(1).max(128),
    gitCommit: GitCommitHexSchema,
    treeSha256: Sha256HexSchema,
    pinnedBy: z.literal("owner"),
    pinnedAt: z.number().int().nonnegative(),
  })
  .strict();
export type BotSkill = z.infer<typeof BotSkillSchema>;

export const GuardModeSchema = z.enum(["ask_every_time", "daily_allowance", "deny"]);
export type GuardMode = z.infer<typeof GuardModeSchema>;

export const BotGuardSchema = z
  .object({
    botId: z.string().min(1).max(128),
    guard: z.string().min(1).max(128),
    mode: GuardModeSchema,
    dailyCap: z.number().int().positive().nullable(),
    perActionCapMinor: z.number().int().nonnegative().nullable(),
    tz: z.string().min(1).max(64),
  })
  .strict()
  .superRefine((val, ctx) => {
    if (
      (val.guard === "financial" || val.guard === "destructive") &&
      val.mode === "daily_allowance"
    ) {
      ctx.addIssue({
        code: "custom",
        path: ["mode"],
        message: "financial and destructive guards cannot use daily_allowance mode",
      });
    }
    const isAllowance = val.mode === "daily_allowance";
    const hasCap = val.dailyCap !== null;
    if (isAllowance !== hasCap) {
      ctx.addIssue({
        code: "custom",
        path: ["dailyCap"],
        message: "dailyCap must be set if and only if mode is daily_allowance",
      });
    }
  });
export type BotGuard = z.infer<typeof BotGuardSchema>;

export const ApprovalStatusSchema = z.enum([
  "pending",
  "approved",
  "denied",
  "consumed",
  "expired",
  "void",
]);
export type ApprovalStatus = z.infer<typeof ApprovalStatusSchema>;

export const ActionClassSchema = z.enum([
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
]);
export type ActionClass = z.infer<typeof ActionClassSchema>;

export const ApprovalChannelSchema = z.enum(["desktop", "mobile", "telegram", "slack", "discord"]);
export type ApprovalChannel = z.infer<typeof ApprovalChannelSchema>;

export const BotApprovalSchema = z
  .object({
    approvalId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    actionId: z.string().min(1).max(128),
    actionClass: ActionClassSchema,
    payloadSha256: Sha256HexSchema,
    policyEpoch: z.number().int().min(1),
    status: ApprovalStatusSchema,
    createdAt: z.number().int().nonnegative(),
    expiresAt: z.number().int().positive(),
    approvedAt: z.number().int().nonnegative().nullable(),
    consumedAt: z.number().int().nonnegative().nullable(),
    approvedBy: z.string().min(1).max(128).nullable(),
    channel: ApprovalChannelSchema.nullable(),
  })
  .strict();
export type BotApproval = z.infer<typeof BotApprovalSchema>;

export const ActionTargetSchema = z
  .object({
    kind: z.enum(["path", "origin", "connector", "recipient", "bot", "repo"]),
    value: z.string().min(1).max(2048),
    urlSha256: Sha256HexSchema.optional(),
    elementSha256: Sha256HexSchema.optional(),
  })
  .strict();
export type ActionTarget = z.infer<typeof ActionTargetSchema>;

export const ActionAmountSchema = z
  .object({
    currency: z.string().length(3),
    minor: z.number().int().nonnegative(),
  })
  .strict();
export type ActionAmount = z.infer<typeof ActionAmountSchema>;

export const ActionDescriptorSchema = z
  .object({
    actionId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    chainId: z.string().min(1).max(128),
    tool: z.string().min(1).max(128),
    class: ActionClassSchema,
    reversible: z.boolean().nullable(),
    target: ActionTargetSchema,
    amount: ActionAmountSchema.optional(),
    payloadSha256: Sha256HexSchema,
    taint: z.boolean(),
    policyEpoch: z.number().int().min(1),
    connectorId: z.string().min(1).max(128).optional(),
    toolManifestSha256: Sha256HexSchema.optional(),
    guardKey: z.string().min(1).max(128).optional(),
    credentialId: z.string().min(1).max(128).optional(),
    inRoomHandoff: z.boolean().optional(),
  })
  .strict();
export type ActionDescriptor = z.infer<typeof ActionDescriptorSchema>;

export const DecisionSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("allow"), rule: z.string().min(1) }).strict(),
  z
    .object({
      kind: z.literal("ask"),
      rule: z.string().min(1),
      approvalTtlSec: z.number().int().positive(),
    })
    .strict(),
  z.object({ kind: z.literal("deny"), rule: z.string().min(1) }).strict(),
]);
export type Decision = z.infer<typeof DecisionSchema>;

export const RegisteredToolSchema = z
  .object({
    tool: z.string().min(1).max(128),
    class: ActionClassSchema,
    reversible: z.boolean(),
    connectorId: z.string().min(1).max(128).optional(),
    guardKey: z.string().min(1).max(128).optional(),
  })
  .strict();
export type RegisteredTool = z.infer<typeof RegisteredToolSchema>;

export const CredentialGrantSchema = z
  .object({
    credentialId: z.string().min(1).max(128),
    origin: z.string().min(1).max(512),
  })
  .strict();
export type CredentialGrant = z.infer<typeof CredentialGrantSchema>;

export const PolicySnapshotSchema = z
  .object({
    botId: z.string().min(1).max(128),
    botState: BotStateSchema,
    autonomyLevel: AutonomyLevelSchema,
    policyEpoch: z.number().int().min(1),
    estop: z.boolean(),
    chainAuthorityCeiling: AutonomyLevelSchema.default(3),
    capabilities: z.array(BotCapabilitySchema),
    connections: z.array(BotConnectionSchema),
    guards: z.array(BotGuardSchema),
    guardRemainingByKey: z.record(z.string(), z.number().int().nonnegative()).default({}),
    knownRecipients: z.array(z.string()).default([]),
    scopedWriteExternalTargets: z.array(z.string()).default([]),
    allowedRepos: z.array(z.string()).default([]),
    credentialGrants: z.array(CredentialGrantSchema).default([]),
    registeredTools: z.array(RegisteredToolSchema).default([]),
  })
  .strict();
export type PolicySnapshot = z.infer<typeof PolicySnapshotSchema>;

export const AmbientStatusSchema = z
  .object({
    working: z
      .array(
        z
          .object({
            botId: z.string().min(1).max(128),
            name: z.string().min(1).max(120),
            verb: z.enum(["thinking", "browsing", "waiting", "delegating"]),
          })
          .strict(),
      )
      .max(5),
    pendingApprovals: z.number().int().nonnegative(),
    openTakeovers: z.number().int().nonnegative(),
    needsYou: z.number().int().nonnegative(),
    estop: z.boolean(),
  })
  .strict();
export type AmbientStatus = z.infer<typeof AmbientStatusSchema>;

export const ActionTicketSchema = z
  .object({
    ticketId: z.string().min(1).max(128),
    cardId: z.string().min(1).max(128),
    approvalId: z.string().min(1).max(128),
    action: z.enum(["approve", "deny", "skip", "signoff", "pause_routine", "run_less_often"]),
    payloadSha256: Sha256HexSchema,
    botId: z.string().min(1).max(128),
    policyEpoch: z.number().int().min(1),
    channel: ApprovalChannelSchema,
    deviceBinding: z.string().min(1).max(256),
    exp: z.number().int().positive(),
    nonce: z.string().min(1).max(128),
    mac: z.string().min(1).max(256),
  })
  .strict();
export type ActionTicket = z.infer<typeof ActionTicketSchema>;
