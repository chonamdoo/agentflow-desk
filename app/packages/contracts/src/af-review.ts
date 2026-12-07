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
});
export type AfReviewUnit = z.infer<typeof AfReviewUnit>;

export const AfReviewStatusResponse = z.object({
  projectId: z.string().min(1),
  supportsReviewConfig: z.boolean().default(false),
  degradedReason: z.string().nullable().optional(),
  kitCapabilities: z.array(z.string()).default([]),
  profile: z.string().nullable().optional(),
  backend: z.string().nullable().optional(),
  floor: z.string().default("cross_provider"),
  required: z.number().int().positive().default(2),
  usableCount: z.number().int().nonnegative().default(0),
  maxParallelCap: z.number().int().positive().default(2),
  recommendedMaxParallel: z.number().int().positive().default(1),
  drift: z.string().default("none"),
  declared: AfReviewDeclaredConfig.default({ slots: [], maxParallel: 1 }),
  units: z.array(AfReviewUnit).default([]),
  availableModels: z.record(z.string(), z.array(AfReviewModelOption)).default({}),
  supportsEffort: z.record(z.string(), z.boolean()).default({}),
  checkedAt: z.string().default(""),
});
export type AfReviewStatusResponse = z.infer<typeof AfReviewStatusResponse>;

export const AfReviewPreflightSummary = z.object({
  supportsReviewConfig: z.boolean().default(false),
  floor: z.string().default("cross_provider"),
  required: z.number().int().positive().default(2),
  usableCount: z.number().int().nonnegative().default(0),
  recommendedMaxParallel: z.number().int().positive().default(1),
  drift: z.string().default("none"),
  declared: AfReviewDeclaredConfig.default({ slots: [], maxParallel: 1 }),
  units: z.array(AfReviewUnit).default([]),
  checkedAt: z.string().default(""),
});
export type AfReviewPreflightSummary = z.infer<typeof AfReviewPreflightSummary>;

export const UpdateAfReviewConfigRequest = z.object({
  projectId: z.string().min(1),
  slots: z.array(AfReviewDeclaredSlot).min(1),
  maxParallel: z.number().int().positive(),
});
export type UpdateAfReviewConfigRequest = z.infer<typeof UpdateAfReviewConfigRequest>;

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
