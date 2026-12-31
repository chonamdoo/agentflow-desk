import { z } from "zod";

export const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
export const GIT_COMMIT_HEX_RE = /^[0-9a-f]{40}$/;
export const BOT_SLUG_RE = /^[a-z0-9][a-z0-9-]{1,30}$/;
export const VAULT_REF_RE = /^vault:[a-zA-Z0-9._:-]{1,200}$/;
export const PROVIDER_VAULT_REF_RE = /^vault:provider\.[a-z0-9][a-z0-9-]{0,62}\.apiKey$/;
export const PROVIDER_ADAPTER_ID_RE = /^[a-z0-9][a-z0-9-]{0,62}$/;
export const GUARD_KEY_RE = /^[a-z0-9][a-z0-9:_-]{0,127}$/;
export const AF_DELEGATION_REQUEST_ID_NAMESPACE = "7c9e6679-7425-40de-944b-e07fc1f90ae7" as const;

const ENDPOINT_ALLOWED_HARNESSES = new Set<string>([
  "ollama",
  "lmstudio",
  "acp",
  "openai-compat",
  "http-media",
]);
const HTTP_API_HARNESSES = new Set<string>(["openai-compat", "http-media"]);
const LOOPBACK_HOSTS = new Set<string>(["127.0.0.1", "localhost", "::1", "[::1]"]);

export function isValidIanaTimeZone(tz: string): boolean {
  if (tz.length === 0 || tz.length > 64) return false;
  try {
    new Intl.DateTimeFormat("en-CA", { timeZone: tz });
    return true;
  } catch {
    return false;
  }
}

export function isHighRiskGuardKey(guard: string): boolean {
  const normalized = guard.toLowerCase();
  return (
    normalized === "financial" ||
    normalized === "destructive" ||
    normalized.startsWith("financial:") ||
    normalized.startsWith("destructive:")
  );
}

export function validateProviderEndpoint(
  harness: string,
  endpoint: string | null,
  allowedHosts?: readonly string[],
): string | null {
  if (endpoint === null) {
    if (HTTP_API_HARNESSES.has(harness)) {
      return `endpoint is required for ${harness} harness`;
    }
    return null;
  }
  if (!ENDPOINT_ALLOWED_HARNESSES.has(harness)) {
    return `endpoint is only allowed for ollama, lmstudio, acp, openai-compat, or http-media harnesses (got ${harness})`;
  }
  let parsed: URL;
  try {
    parsed = new URL(endpoint);
  } catch {
    return "endpoint must be a valid URL";
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return "endpoint scheme must be http or https";
  }
  if (parsed.username !== "" || parsed.password !== "") {
    return "endpoint must not contain userinfo credentials";
  }
  if (parsed.search !== "" || parsed.hash !== "") {
    return "endpoint must not contain query parameters or fragments";
  }
  const host = parsed.hostname.toLowerCase();
  const isLoopback = LOOPBACK_HOSTS.has(host);
  if (HTTP_API_HARNESSES.has(harness) && !isLoopback && parsed.protocol !== "https:") {
    return `non-loopback endpoint for ${harness} must use https://`;
  }
  if (allowedHosts !== undefined) {
    const allowSet = new Set(allowedHosts.map((h) => h.toLowerCase()));
    if (!isLoopback && !allowSet.has(host)) {
      return `endpoint host '${host}' must be loopback or owner-allowlisted`;
    }
  }
  return null;
}

export const Sha256HexSchema = z.string().regex(SHA256_HEX_RE);
export const P45Sha256HexSchema = Sha256HexSchema;
export const GitCommitHexSchema = z.string().regex(GIT_COMMIT_HEX_RE);

export function stableStringify(value: unknown): string {
  if (value === null) return "null";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new Error(`Non-finite number in stableStringify: ${String(value)}`);
    }
    return JSON.stringify(Object.is(value, -0) ? 0 : value);
  }
  if (typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value)) {
    return `[${value.map((item) => (item === undefined ? "null" : stableStringify(item))).join(",")}]`;
  }
  if (typeof value === "object") {
    const obj = value as Record<string, unknown>;
    const keys = Object.keys(obj).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    const entries: string[] = [];
    for (const key of keys) {
      const prop = obj[key];
      if (prop === undefined) continue;
      entries.push(`${JSON.stringify(key)}:${stableStringify(prop)}`);
    }
    return `{${entries.join(",")}}`;
  }
  throw new Error(`Unsupported value type in stableStringify: ${typeof value}`);
}
export const BotSlugSchema = z.string().regex(BOT_SLUG_RE);
export const VaultRefSchema = z.string().regex(VAULT_REF_RE);
export const GuardKeySchema = z.string().regex(GUARD_KEY_RE);

const DIRECT_API_HARNESS_IDS = [
  "anthropic-messages",
  "openai-responses",
  "google-generate-content",
] as const;
const DIRECT_API_HARNESSES = new Set<string>(DIRECT_API_HARNESS_IDS);
export function isDirectApiHarness(harness: string): boolean {
  return DIRECT_API_HARNESSES.has(harness);
}

export const HarnessIdSchema = z.string().regex(PROVIDER_ADAPTER_ID_RE);
export type HarnessId = z.infer<typeof HarnessIdSchema>;

export const ProviderAuthModeSchema = z.enum(["host_cli_login", "vault_ref", "none"]);
export type ProviderAuthMode = z.infer<typeof ProviderAuthModeSchema>;

const providerBindingSharedFields = {
  harness: HarnessIdSchema,
  accountId: z.string().min(1).max(128).nullable().optional(),
  model: z.string().min(1).max(128),
  authMode: ProviderAuthModeSchema,
  adapter: z.string().regex(PROVIDER_ADAPTER_ID_RE).nullable().optional(),
};
const ProviderBindingResponseObjectSchema = z
  .object({
    bindingId: z.string().min(1).max(128),
    ...providerBindingSharedFields,
    vaultRef: VaultRefSchema.nullable().default(null),
    endpoint: z.string().max(512).nullable().default(null),
  })
  .strict();
const ProviderBindingRequestObjectSchema = z
  .object({
    bindingId: z.string().min(1).max(128).optional(),
    ...providerBindingSharedFields,
    vaultRef: VaultRefSchema.nullable().optional(),
    endpoint: z.string().max(512).nullable().optional(),
  })
  .strict();
type ProviderBindingShape = z.infer<typeof ProviderBindingRequestObjectSchema>;
type ProviderBindingRole = "request" | "response";

function checkDirectApiBinding(
  val: ProviderBindingShape,
  ctx: z.RefinementCtx,
  role: ProviderBindingRole,
): void {
  if (val.accountId == null || val.accountId.trim().length === 0) {
    ctx.addIssue({
      code: "custom",
      path: ["accountId"],
      message: `accountId is required for ${val.harness} harness`,
    });
  }
  if (val.authMode !== "vault_ref") {
    ctx.addIssue({
      code: "custom",
      path: ["authMode"],
      message: `authMode must be vault_ref for ${val.harness} harness`,
    });
  }
  const model = val.model.trim().toLowerCase();
  if (model.length === 0 || model === "default") {
    ctx.addIssue({
      code: "custom",
      path: ["model"],
      message: `model must be explicit for ${val.harness} harness`,
    });
  }
  const forbidden =
    role === "request"
      ? (value: unknown) => value !== undefined
      : (value: unknown) => value != null;
  if (forbidden(val.endpoint)) {
    ctx.addIssue({
      code: "custom",
      path: ["endpoint"],
      message: `endpoint is not allowed for ${val.harness} harness`,
    });
  }
  if (forbidden(val.adapter)) {
    ctx.addIssue({
      code: "custom",
      path: ["adapter"],
      message: `adapter is not allowed for ${val.harness} harness`,
    });
  }
  if (role === "request") {
    if (val.vaultRef !== undefined) {
      ctx.addIssue({
        code: "custom",
        path: ["vaultRef"],
        message: `vaultRef is filled by the server for ${val.harness} harness`,
      });
    }
  } else if (val.vaultRef == null || !PROVIDER_VAULT_REF_RE.test(val.vaultRef)) {
    ctx.addIssue({
      code: "custom",
      path: ["vaultRef"],
      message: "vaultRef must match vault:provider.<slug>.apiKey",
    });
  }
}

function checkProviderBinding(
  val: ProviderBindingShape,
  ctx: z.RefinementCtx,
  role: ProviderBindingRole,
): void {
  if (DIRECT_API_HARNESSES.has(val.harness)) {
    checkDirectApiBinding(val, ctx, role);
    return;
  }
  const vaultRef = val.vaultRef ?? null;
  const endpoint = val.endpoint ?? null;
  const needsVault = val.authMode === "vault_ref";
  const hasVault = vaultRef !== null;
  if (needsVault !== hasVault) {
    ctx.addIssue({
      code: "custom",
      path: ["vaultRef"],
      message: "vaultRef must be non-null if and only if authMode is vault_ref",
    });
  }
  const isHttpMedia = val.harness === "http-media";
  const hasAdapter = val.adapter != null;
  if (isHttpMedia !== hasAdapter) {
    ctx.addIssue({
      code: "custom",
      path: ["adapter"],
      message: isHttpMedia
        ? "adapter is required for http-media harness"
        : "adapter is only allowed for http-media harness",
    });
  }
  const isHttpApi = HTTP_API_HARNESSES.has(val.harness);
  if (isHttpApi && val.authMode === "host_cli_login") {
    ctx.addIssue({
      code: "custom",
      path: ["authMode"],
      message: `host_cli_login authMode is not allowed for ${val.harness} harness`,
    });
  }
  const endpointError = validateProviderEndpoint(val.harness, endpoint);
  if (endpointError !== null) {
    ctx.addIssue({
      code: "custom",
      path: ["endpoint"],
      message: endpointError,
    });
    return;
  }
  if (isHttpApi && endpoint !== null) {
    const host = new URL(endpoint).hostname.toLowerCase();
    const isLoopback = LOOPBACK_HOSTS.has(host);
    if (!isLoopback) {
      if (val.authMode !== "vault_ref") {
        ctx.addIssue({
          code: "custom",
          path: ["authMode"],
          message: `non-loopback ${val.harness} endpoint requires authMode 'vault_ref'`,
        });
      } else if (vaultRef !== null && !PROVIDER_VAULT_REF_RE.test(vaultRef)) {
        ctx.addIssue({
          code: "custom",
          path: ["vaultRef"],
          message: "non-loopback HTTP provider vaultRef must match vault:provider.<slug>.apiKey",
        });
      }
    } else if (
      val.authMode === "vault_ref" &&
      vaultRef !== null &&
      !PROVIDER_VAULT_REF_RE.test(vaultRef)
    ) {
      ctx.addIssue({
        code: "custom",
        path: ["vaultRef"],
        message: "HTTP provider vaultRef must match vault:provider.<slug>.apiKey",
      });
    }
  }
}

export const ProviderBindingRequestSchema = ProviderBindingRequestObjectSchema.superRefine(
  (val, ctx) => checkProviderBinding(val, ctx, "request"),
).transform((val) =>
  DIRECT_API_HARNESSES.has(val.harness)
    ? val
    : { ...val, vaultRef: val.vaultRef ?? null, endpoint: val.endpoint ?? null },
);
export type ProviderBindingRequest = z.infer<typeof ProviderBindingRequestSchema>;

export const ProviderBindingSchema = ProviderBindingResponseObjectSchema.superRefine((val, ctx) =>
  checkProviderBinding(val, ctx, "response"),
);
export type ProviderBinding = z.infer<typeof ProviderBindingSchema>;

const BotAnswerProblemSchema = z.object({ code: z.string(), message: z.string() });
export const BotAnsweredBySchema = z.object({
  source: z.enum(["bot_model", "binding", "default"]),
  provider: z.string().nullable(),
  providerLabel: z.string().nullable(),
  model: z.string().nullable(),
  accountId: z.string().nullable(),
  error: BotAnswerProblemSchema.optional(),
});
export type BotAnsweredBy = z.infer<typeof BotAnsweredBySchema>;

export const BotAnswerChangeSchema = z.object({
  botId: z.string(),
  displayName: z.string(),
  before: BotAnsweredBySchema.nullable(),
  after: BotAnsweredBySchema,
  blocked: BotAnswerProblemSchema.nullable(),
});
export type BotAnswerChange = z.infer<typeof BotAnswerChangeSchema>;

export const BotKindSchema = z.enum(["primary", "specialist", "ephemeral"]);
export type BotKind = z.infer<typeof BotKindSchema>;

export const BotStateSchema = z.enum(["active", "paused", "estopped", "archived"]);
export type BotState = z.infer<typeof BotStateSchema>;

export const AutonomyLevelSchema = z.union([
  z.literal(0),
  z.literal(1),
  z.literal(2),
  z.literal(3),
]);
export type AutonomyLevel = z.infer<typeof AutonomyLevelSchema>;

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
    bindingId: z.string().min(1).max(128).nullable(),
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
    vaultRef: VaultRefSchema.nullable(),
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
    guard: GuardKeySchema,
    mode: GuardModeSchema,
    dailyCap: z.number().int().positive().nullable(),
    perActionCapMinor: z.number().int().nonnegative().nullable(),
    tz: z.string().min(1).max(64),
  })
  .strict()
  .superRefine((val, ctx) => {
    if (isHighRiskGuardKey(val.guard) && val.mode === "daily_allowance") {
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
    if (!isValidIanaTimeZone(val.tz)) {
      ctx.addIssue({
        code: "custom",
        path: ["tz"],
        message: `invalid IANA timezone '${val.tz}'`,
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

export const CANONICAL_ACTION_CLASSES = [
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
] as const;

export const P45_CANONICAL_ACTION_CLASSES = CANONICAL_ACTION_CLASSES;
export const P45_ACTION_CLASSES = CANONICAL_ACTION_CLASSES;
export const ActionClassSchema = z.enum(CANONICAL_ACTION_CLASSES);
export type ActionClass = z.infer<typeof ActionClassSchema>;
export const P45ActionClassSchema = ActionClassSchema;
export type P45ActionClass = ActionClass;

export const P45_DELIVERABLE_TYPES = [
  "csv",
  "pdf",
  "media",
  "image_set",
  "email_draft",
  "post_draft",
  "research_report",
  "ledger_entry",
  "skill_patch",
  "external_effect",
  "af_run",
  "bot_page",
  "calendar_ics",
] as const;
export const P45DeliverableTypeSchema = z.enum(P45_DELIVERABLE_TYPES);
export type P45DeliverableType = z.infer<typeof P45DeliverableTypeSchema>;

export const ApprovalChannelSchema = z.enum(["desktop", "mobile", "telegram", "slack", "discord"]);
export type ApprovalChannel = z.infer<typeof ApprovalChannelSchema>;

export const EstopClearChannelSchema = z.enum(["desktop", "mobile_biometric"]);
export type EstopClearChannel = z.infer<typeof EstopClearChannelSchema>;

export const BotApprovalSchema = z
  .object({
    approvalId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    actionId: z.string().min(1).max(128),
    actionClass: ActionClassSchema,
    reversible: z.boolean(),
    tainted: z.boolean(),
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
  .strict()
  .superRefine((val, ctx) => {
    if (val.expiresAt <= val.createdAt) {
      ctx.addIssue({
        code: "custom",
        path: ["expiresAt"],
        message: "expiresAt must be greater than createdAt",
      });
    }
    if ((val.status === "consumed") !== (val.consumedAt !== null)) {
      ctx.addIssue({
        code: "custom",
        path: ["consumedAt"],
        message: "consumedAt must be set if and only if status is consumed",
      });
    }
  });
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
    toolManifestSha256: Sha256HexSchema.optional(),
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
    guardKey: GuardKeySchema.optional(),
  })
  .strict();
export type RegisteredTool = z.infer<typeof RegisteredToolSchema>;

export const CredentialGrantSchema = z
  .object({
    botId: z.string().min(1).max(128),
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
    chainAuthorityCeiling: AutonomyLevelSchema.default(0),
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
    ticketId: z.string().min(8).max(128),
    cardId: z.string().min(1).max(128),
    approvalId: z.string().min(1).max(128),
    action: z.enum(["approve", "deny", "skip", "signoff", "pause_routine", "run_less_often"]),
    payloadSha256: Sha256HexSchema,
    botId: z.string().min(1).max(128),
    policyEpoch: z.number().int().min(1),
    channel: ApprovalChannelSchema,
    deviceBinding: z.string().min(1).max(256),
    exp: z.number().int().positive(),
    nonce: z.string().min(16).max(64),
    mac: Sha256HexSchema,
  })
  .strict();
export type ActionTicket = z.infer<typeof ActionTicketSchema>;

export const RoutineMissedPolicySchema = z.enum(["skip", "run_once_on_wake", "catch_up"]);
export type RoutineMissedPolicy = z.infer<typeof RoutineMissedPolicySchema>;

export const RoutineOverlapPolicySchema = z.enum(["skip", "queue", "run_anyway"]);
export type RoutineOverlapPolicy = z.infer<typeof RoutineOverlapPolicySchema>;

export const RoutineScheduleModeSchema = z.enum([
  "daily",
  "weekly",
  "interval",
  "monthly",
  "custom",
  "off",
  "first_chat",
]);
export type RoutineScheduleMode = z.infer<typeof RoutineScheduleModeSchema>;

export const RoutineQuietHoursSchema = z
  .object({
    start: z.string().regex(/^\d{2}:\d{2}$/),
    end: z.string().regex(/^\d{2}:\d{2}$/),
    timezone: z.string().trim().min(1).max(64).optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    if (val.timezone !== undefined && !isValidIanaTimeZone(val.timezone)) {
      ctx.addIssue({
        code: "custom",
        path: ["timezone"],
        message: `invalid IANA timezone '${val.timezone}'`,
      });
    }
  });
export type RoutineQuietHours = z.infer<typeof RoutineQuietHoursSchema>;

const RoutineBaseFields = {
  title: z.string().trim().min(1).max(160),
  promptMd: z.string().trim().min(1).max(16_384),
  cron: z.string().trim().min(1).max(120),
  cronExpr: z.string().trim().min(1).max(120),
  timezone: z.string().trim().min(1).max(64).refine(isValidIanaTimeZone, "invalid IANA timezone"),
  timezoneRule: z.enum(["legacy", "local"]),
  scheduleMode: RoutineScheduleModeSchema,
  timeOfDay: z.string().trim().max(16),
  daysOfWeek: z.array(z.string().trim().min(1).max(16)).max(7),
  dayOfMonth: z.number().int().min(1).max(31),
  intervalMinutes: z.number().int().min(1).max(1_440),
  intervalHours: z.number().int().min(1).max(24),
  missedPolicy: RoutineMissedPolicySchema,
  maxCatchUp: z.number().int().min(1).max(10),
  overlapPolicy: RoutineOverlapPolicySchema,
  quietHours: RoutineQuietHoursSchema.nullable(),
  critical: z.boolean(),
  skillIds: z.array(z.string().trim().min(1).max(128)).max(24),
  workflowId: z.string().trim().min(1).max(128).nullable(),
};

export const CreateBotRoutineRequestSchema = z
  .object({
    routineId: z
      .string()
      .trim()
      .min(1)
      .max(96)
      .regex(/^[a-zA-Z0-9][a-zA-Z0-9:_-]{0,95}$/)
      .optional(),
    title: RoutineBaseFields.title,
    promptMd: RoutineBaseFields.promptMd.optional(),
    cron: RoutineBaseFields.cron.optional(),
    cronExpr: RoutineBaseFields.cronExpr.optional(),
    timezone: RoutineBaseFields.timezone.optional(),
    timezoneRule: RoutineBaseFields.timezoneRule.optional(),
    scheduleMode: RoutineBaseFields.scheduleMode.optional(),
    timeOfDay: RoutineBaseFields.timeOfDay.optional(),
    daysOfWeek: RoutineBaseFields.daysOfWeek.optional(),
    dayOfMonth: RoutineBaseFields.dayOfMonth.optional(),
    intervalMinutes: RoutineBaseFields.intervalMinutes.optional(),
    intervalHours: RoutineBaseFields.intervalHours.optional(),
    missedPolicy: RoutineBaseFields.missedPolicy.optional(),
    maxCatchUp: RoutineBaseFields.maxCatchUp.optional(),
    overlapPolicy: RoutineBaseFields.overlapPolicy.optional(),
    quietHours: RoutineBaseFields.quietHours.optional(),
    critical: RoutineBaseFields.critical.optional(),
    skillIds: RoutineBaseFields.skillIds.optional(),
    workflowId: RoutineBaseFields.workflowId.optional(),
    paused: z.boolean().optional(),
  })
  .strict();
export type CreateBotRoutineRequest = z.infer<typeof CreateBotRoutineRequestSchema>;

export const PatchBotRoutineRequestSchema = z
  .object({
    paused: z.boolean().optional(),
    title: RoutineBaseFields.title.optional(),
    promptMd: RoutineBaseFields.promptMd.optional(),
    cron: RoutineBaseFields.cron.optional(),
    cronExpr: RoutineBaseFields.cronExpr.optional(),
    timezone: RoutineBaseFields.timezone.optional(),
    timezoneRule: RoutineBaseFields.timezoneRule.optional(),
    scheduleMode: RoutineBaseFields.scheduleMode.optional(),
    timeOfDay: RoutineBaseFields.timeOfDay.optional(),
    daysOfWeek: RoutineBaseFields.daysOfWeek.optional(),
    dayOfMonth: RoutineBaseFields.dayOfMonth.optional(),
    intervalMinutes: RoutineBaseFields.intervalMinutes.optional(),
    intervalHours: RoutineBaseFields.intervalHours.optional(),
    missedPolicy: RoutineBaseFields.missedPolicy.optional(),
    maxCatchUp: RoutineBaseFields.maxCatchUp.optional(),
    overlapPolicy: RoutineBaseFields.overlapPolicy.optional(),
    quietHours: RoutineBaseFields.quietHours.optional(),
    critical: RoutineBaseFields.critical.optional(),
    skillIds: RoutineBaseFields.skillIds.optional(),
    workflowId: RoutineBaseFields.workflowId.optional(),
  })
  .refine((data) => Object.values(data).some((value) => value !== undefined), {
    message: "At least one routine field is required",
  });
export type PatchBotRoutineRequest = z.infer<typeof PatchBotRoutineRequestSchema>;

export const RoomReplyTargetSchema = z.discriminatedUnion("mode", [
  z
    .object({
      mode: z.literal("bot"),
      botId: z.string().trim().min(1).max(128),
    })
    .strict(),
  z
    .object({
      mode: z.literal("all"),
    })
    .strict(),
]);
export type RoomReplyTarget = z.infer<typeof RoomReplyTargetSchema>;

export const RoomActionKindSchema = z.enum([
  "save_research_artifact",
  "generate_wireframe_preview",
  "start_coding_new_branch",
  "create_new_project",
  "continue_with_bot",
  "dismiss",
]);
export type RoomActionKind = z.infer<typeof RoomActionKindSchema>;
