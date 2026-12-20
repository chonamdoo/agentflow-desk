import { z } from "zod";

const provider = z.enum(["claude", "codex", "agy"]);
const providers = z
  .array(provider)
  .min(1)
  .max(3)
  .refine((ids) => new Set(ids).size === ids.length);
const count = z.int().nonnegative();

export const SkillEvaluationConfig = z.strictObject({
  enabled: z.boolean(),
  providers,
  onModel: z.boolean(),
  onCli: z.boolean(),
  onSkill: z.boolean(),
  onFailure: z.boolean(),
  idleMinutes: z.int().min(1).max(120),
  monthlyLimit: z.int().min(1).max(100),
});
export type SkillEvaluationConfig = z.infer<typeof SkillEvaluationConfig>;

const hash = z.string().regex(/^[a-f0-9]{64}$/);
const identifier = z.string().regex(/^[a-zA-Z0-9._:/ -]{1,100}$/);
const mcp = z.strictObject({
  skillId: z.string().regex(/^[a-z0-9-]{1,64}$/),
  skillHash: hash,
  status: z.enum(["read", "listed", "failed"]),
});

const row = z
  .strictObject({
    provider,
    model: identifier,
    task: z.enum(["simple", "complex"]),
    arm: z.enum(["pre", "post"]),
    passed: z.boolean(),
    tokens: z.int().min(1).max(1_000_000_000).nullable(),
    elapsedMs: z.int().min(1).max(86_400_000),
    runId: identifier,
    inputHash: hash,
    graderHash: hash,
    evidenceHash: hash,
    delivered: z.boolean(),
    completed: z.boolean(),
    mcp: mcp.optional(),
  })
  .refine((r) => !r.mcp || r.arm === "post");

export const SkillEvaluationImport = z.strictObject({
  planId: z.string().min(1),
  rows: z.array(row).min(1).max(12),
});

export const SkillEvaluationRequest = z.discriminatedUnion("action", [
  SkillEvaluationImport.extend({ action: z.literal("import"), revision: count }),
  z.strictObject({ action: z.literal("save"), revision: count, config: SkillEvaluationConfig }),
  z.strictObject({ action: z.enum(["restore", "approve", "evaluate"]), revision: count }),
]);
export type SkillEvaluationRequest = z.infer<typeof SkillEvaluationRequest>;

const metrics = z.object({ passed: count, tokens: count.nullable(), elapsedMs: count });

const run = z.object({
  at: z.iso.datetime({ offset: true }),
  reason: z.enum(["model", "cli", "skill", "failure", "manual", "enabled", "records"]),
  results: z.array(
    z.object({
      provider,
      model: z.string(),
      mcp: mcp.optional(),
      decision: z.enum(["unmeasured", "insufficient", "keep", "recommend", "regression"]),
      reducedTasks: z.array(z.enum(["simple", "complex"])),
      pairs: count,
      rounds: count.max(3),
      before: metrics.nullable(),
      after: metrics.nullable(),
    }),
  ),
});

export const SkillEvaluationState = z.object({
  revision: count,
  config: SkillEvaluationConfig,
  canRestore: z.boolean(),
  used: count,
  pending: z.boolean(),
  disabled: z.boolean(),
  planId: z.string().nullable(),
  plan: z
    .object({
      id: z.string().min(1),
      projectId: z.string().min(1),
      providers,
      binding: z.string().min(1),
      skillHash: hash,
      expiresAt: z.iso.datetime({ offset: true }),
    })
    .nullable(),
  history: z.array(run),
});
export type SkillEvaluationState = z.infer<typeof SkillEvaluationState>;
