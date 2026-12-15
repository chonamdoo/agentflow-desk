import { z } from "zod";

export const AfReviewDeclaredSlot = z.object({
  provider: z.string().min(1),
  model: z.string().nullable().optional(),
  effort: z.string().nullable().optional(),
});
export type AfReviewDeclaredSlot = z.infer<typeof AfReviewDeclaredSlot>;

export const AfReviewDeclaredConfig = z.object({
  slots: z.array(AfReviewDeclaredSlot).default([]),
  maxParallel: z.number().int().positive().default(1),
});
export type AfReviewDeclaredConfig = z.infer<typeof AfReviewDeclaredConfig>;

export const AfReviewModelOption = z.object({
  id: z.string().min(1),
  label: z.string().nullable().optional(),
  efforts: z.array(z.string()).default([]),
  defaultEffort: z.string().nullable().optional(),
});
export type AfReviewModelOption = z.infer<typeof AfReviewModelOption>;

export const AfReviewPolicyCandidate = z
  .object({
    provider: z.string().min(1),
    account_id: z.string().min(1).optional(),
    accountId: z.string().min(1).optional(),
    model: z.string().nullable().optional(),
    effort: z.string().nullable().optional(),
  })
  .refine((value) => Boolean((value.account_id ?? value.accountId)?.trim()), {
    message: "account_id is required",
  })
  .transform(({ accountId, account_id, model, effort, provider }) => ({
    provider,
    account_id: (account_id ?? accountId ?? "default").trim(),
    ...(model !== undefined ? { model } : {}),
    ...(effort !== undefined ? { effort } : {}),
  }));
export type AfReviewPolicyCandidate = z.output<typeof AfReviewPolicyCandidate>;

export const AfReviewPolicySlot = z.object({
  id: z.string().min(1),
  primary: AfReviewPolicyCandidate,
  backups: z.array(AfReviewPolicyCandidate).default([]),
});
export type AfReviewPolicySlot = z.infer<typeof AfReviewPolicySlot>;

export const AfReviewPolicy = z
  .object({
    revision: z.string().nullable().optional(),
    parallel: z.boolean().default(false),
    max_rounds: z.number().int().min(1).max(3).optional(),
    maxRounds: z.number().int().min(1).max(3).optional(),
    slots: z.array(AfReviewPolicySlot).min(1),
  })
  .transform(({ maxRounds, max_rounds, revision, parallel, slots }) => ({
    ...(revision !== undefined ? { revision } : {}),
    parallel,
    max_rounds: max_rounds ?? maxRounds ?? 3,
    slots,
  }));
export type AfReviewPolicy = z.output<typeof AfReviewPolicy>;

export const AfStackReviewPolicySnapshot = z.object({
  stack: z.string().min(1),
  profile: z.string().nullable().optional(),
  policy: AfReviewPolicy,
});
export type AfStackReviewPolicySnapshot = z.infer<typeof AfStackReviewPolicySnapshot>;

export const AfReviewPolicyErrorCode = z.enum([
  "invalid_request",
  "empty_slots",
  "invalid_max_rounds",
  "invalid_slot_id",
  "duplicate_slot_id",
  "duplicate_primary_candidate",
  "duplicate_slot_candidate",
  "invalid_provider",
  "duplicate_provider",
  "invalid_account_id",
  "unauthorized_account",
  "invalid_model",
  "invalid_effort",
  "unsupported_combination",
  "provider_unusable",
  "invalid_max_parallel",
  "invalid_floor",
  "invalid_revision",
  "review_revision_conflict",
  "review_policy_required",
  "stack_conflict",
  "kit_too_old",
]);
export type AfReviewPolicyErrorCode = z.infer<typeof AfReviewPolicyErrorCode>;

export const AfReviewUnit = z.object({
  provider: z.string().min(1),
  pinned: z.boolean().default(false),
  version: z.string().nullable().optional(),
  launcher: z.string().nullable().optional(),
  credential: z.string().default("unknown"),
  loggedIn: z.boolean().nullable().optional(),
  loginExpiresAt: z.string().nullable().optional(),
  disabled: z.boolean().default(false),
  usable: z.boolean().default(false),
  reason: z.string().nullable().optional(),
  supportsEffort: z.boolean().default(false),
  accountCount: z.number().int().nonnegative().default(0),
  accountLabels: z.array(z.string()).default([]),
  accountIds: z.array(z.string()).optional(),
});
export type AfReviewUnit = z.infer<typeof AfReviewUnit>;

export const AfReviewStatusResponse = z.object({
  projectId: z.string().min(1),
  supportsReviewConfig: z.boolean().default(false),
  supportsPolicyConfig: z.boolean().optional(),
  degradedReason: z.string().nullable().optional(),
  kitCapabilities: z.array(z.string()).default([]),
  profile: z.string().nullable().optional(),
  backend: z.string().nullable().optional(),
  floor: z.string().default("cross_provider"),
  required: z.number().int().positive().default(2),
  usableCount: z.number().int().nonnegative().default(0),
  legacyMaxSlotCap: z.number().int().positive().optional(),
  runnerMaxParallelCap: z.number().int().positive().optional(),
  maxParallelCap: z.number().int().positive().default(2),
  recommendedMaxParallel: z.number().int().positive().default(1),
  effectiveMaxParallel: z.number().int().positive().optional(),
  independentProviderCount: z.number().int().nonnegative().optional(),
  minRoundsCap: z.number().int().positive().optional(),
  maxRoundsCap: z.number().int().positive().optional(),
  drift: z.string().default("none"),
  revision: z.string().nullable().optional(),
  policy: AfReviewPolicy.nullable().optional(),
  hasExtendedPolicy: z.boolean().optional(),
  policyParseError: z.string().nullable().optional(),
  stackPolicies: z.array(AfStackReviewPolicySnapshot).optional(),
  stackConflict: z.boolean().optional(),
  declared: AfReviewDeclaredConfig.default({ slots: [], maxParallel: 1 }),
  units: z.array(AfReviewUnit).default([]),
  availableModels: z.record(z.string(), z.array(AfReviewModelOption)).default({}),
  supportsEffort: z.record(z.string(), z.boolean()).default({}),
  checkedAt: z.string().default(""),
});
export type AfReviewStatusResponse = z.infer<typeof AfReviewStatusResponse>;

export const AfReviewPreflightSummary = z.object({
  supportsReviewConfig: z.boolean().default(false),
  supportsPolicyConfig: z.boolean().optional(),
  floor: z.string().default("cross_provider"),
  required: z.number().int().positive().default(2),
  usableCount: z.number().int().nonnegative().default(0),
  recommendedMaxParallel: z.number().int().positive().default(1),
  effectiveMaxParallel: z.number().int().positive().optional(),
  independentProviderCount: z.number().int().nonnegative().optional(),
  drift: z.string().default("none"),
  revision: z.string().nullable().optional(),
  policy: AfReviewPolicy.nullable().optional(),
  stackConflict: z.boolean().optional(),
  declared: AfReviewDeclaredConfig.default({ slots: [], maxParallel: 1 }),
  units: z.array(AfReviewUnit).default([]),
  checkedAt: z.string().default(""),
});
export type AfReviewPreflightSummary = z.infer<typeof AfReviewPreflightSummary>;

export const UpdateAfReviewLegacyConfigRequest = z.object({
  projectId: z.string().min(1),
  slots: z.array(AfReviewDeclaredSlot).min(1),
  maxParallel: z.number().int().positive(),
});
export type UpdateAfReviewLegacyConfigRequest = z.infer<typeof UpdateAfReviewLegacyConfigRequest>;

export const UpdateAfReviewPolicyRequest = z.object({
  projectId: z.string().min(1),
  revision: z.string().nullable().optional(),
  policy: AfReviewPolicy,
});
export type UpdateAfReviewPolicyRequest = z.output<typeof UpdateAfReviewPolicyRequest>;

export const UpdateAfReviewConfigRequest = z.union([
  UpdateAfReviewPolicyRequest,
  UpdateAfReviewLegacyConfigRequest,
]);
export type UpdateAfReviewConfigRequest = z.output<typeof UpdateAfReviewConfigRequest>;

export const UpdateAfReviewFloorRequest = z.object({
  projectId: z.string().min(1),
  floor: z.enum(["single", "cross_provider"]),
  confirm: z.literal(true),
});
export type UpdateAfReviewFloorRequest = z.infer<typeof UpdateAfReviewFloorRequest>;

export const AfReviewMutationResponse = z.object({
  ok: z.boolean(),
  status: AfReviewStatusResponse,
});
export type AfReviewMutationResponse = z.infer<typeof AfReviewMutationResponse>;
