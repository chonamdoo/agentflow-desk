import { z } from "zod";
import { ProviderId } from "./common";

const provider = ProviderId;
const providers = z
  .array(provider)
  .min(1)
  .max(32)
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
const boundedCount = z.int().min(0).max(1_000_000_000);
const axis = z.literal("cli");
const mcp = z.strictObject({
  skillId: z.string().regex(/^[a-z0-9-]{1,64}$/),
  skillHash: hash,
  status: z.enum(["read", "listed", "failed"]),
});
const profile = z.strictObject({
  qaHash: hash,
  cliHash: hash,
  permissionsHash: hash,
  settingsHash: hash,
  checksPassed: z.boolean(),
  reportMatched: z.boolean(),
  sideEffects: boundedCount,
  cacheRead: boundedCount,
  cacheWrite: boundedCount,
  toolCalls: boundedCount,
  redirects: boundedCount,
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
    profile: profile.optional(),
  })
  .refine((r) => !r.mcp || r.arm === "post")
  .refine((r) => !(r.profile && r.mcp));

function validImportRows(rows: ReadonlyArray<z.infer<typeof row>>) {
  const first = rows[0];
  if (!first) return false;
  const hasProfile = first.profile !== undefined;
  if (rows.some((r) => (r.profile !== undefined) !== hasProfile)) return false;
  if (!hasProfile) return true;
  const qaHash = first.profile?.qaHash;
  const taskMeta = new Map<string, { inputHash: string; graderHash: string }>();
  const byProvider = new Map<
    string,
    {
      model: string;
      cliHash: string;
      permissionsHash: string;
      settingsHash: string;
      arms: Map<string, Set<string>>;
    }
  >();
  for (const r of rows) {
    const p = r.profile;
    if (!p || p.qaHash !== qaHash) return false;
    const task = taskMeta.get(r.task);
    if (!task) {
      taskMeta.set(r.task, { inputHash: r.inputHash, graderHash: r.graderHash });
    } else if (task.inputHash !== r.inputHash || task.graderHash !== r.graderHash) {
      return false;
    }
    const entry = byProvider.get(r.provider);
    if (!entry) {
      const arms = new Map<string, Set<string>>();
      arms.set(r.task, new Set([r.arm]));
      byProvider.set(r.provider, {
        model: r.model,
        cliHash: p.cliHash,
        permissionsHash: p.permissionsHash,
        settingsHash: p.settingsHash,
        arms,
      });
    } else {
      if (
        entry.model !== r.model ||
        entry.cliHash !== p.cliHash ||
        entry.permissionsHash !== p.permissionsHash ||
        entry.settingsHash !== p.settingsHash
      ) {
        return false;
      }
      const taskArms = entry.arms.get(r.task) ?? new Set<string>();
      if (taskArms.has(r.arm)) return false;
      taskArms.add(r.arm);
      entry.arms.set(r.task, taskArms);
    }
  }
  const simple = taskMeta.get("simple");
  const complex = taskMeta.get("complex");
  if (simple && complex && simple.inputHash === complex.inputHash) return false;
  for (const entry of byProvider.values()) {
    for (const taskArms of entry.arms.values()) {
      if (taskArms.size !== 2) return false;
    }
  }
  return true;
}

const importRows = z.array(row).min(1).max(128).refine(validImportRows);

export const SkillEvaluationImport = z.strictObject({
  planId: z.string().min(1),
  rows: importRows,
});

export const SkillEvaluationRequest = z.discriminatedUnion("action", [
  SkillEvaluationImport.extend({ action: z.literal("import"), revision: count }),
  z.strictObject({ action: z.literal("save"), revision: count, config: SkillEvaluationConfig }),
  z.strictObject({
    action: z.enum(["restore", "approve", "approveprofile", "evaluate"]),
    revision: count,
  }),
]);
export type SkillEvaluationRequest = z.infer<typeof SkillEvaluationRequest>;

const metrics = z.object({
  passed: count,
  tokens: count.nullable(),
  elapsedMs: count,
  checksPassed: count.optional(),
  reportMatched: count.optional(),
  sideEffects: count.optional(),
  cacheRead: count.optional(),
  cacheWrite: count.optional(),
  toolCalls: count.optional(),
  redirects: count.optional(),
});

const summary = z
  .object({
    provider,
    model: z.string(),
    axis: axis.optional(),
    mcp: mcp.optional(),
    decision: z.enum(["unmeasured", "insufficient", "keep", "recommend", "regression"]),
    reducedTasks: z.array(z.enum(["simple", "complex"])),
    pairs: count,
    rounds: count.max(3),
    before: metrics.nullable(),
    after: metrics.nullable(),
  })
  .refine((r) => !(r.axis === "cli" && r.mcp));

const run = z.object({
  at: z.iso.datetime({ offset: true }),
  reason: z.enum(["model", "cli", "skill", "failure", "manual", "enabled", "records"]),
  results: z.array(summary),
});

const evaluationPlan = z
  .object({
    id: z.string().min(1),
    projectId: z.string().min(1),
    providers,
    binding: z.string().min(1),
    skillHash: hash,
    expiresAt: z.iso.datetime({ offset: true }),
    axis: axis.optional(),
    qaHash: hash.optional(),
  })
  .refine((p) => (p.axis === "cli" ? p.qaHash !== undefined : p.qaHash === undefined));

export const SkillEvaluationState = z.object({
  revision: count,
  config: SkillEvaluationConfig,
  canRestore: z.boolean(),
  used: count,
  pending: z.boolean(),
  disabled: z.boolean(),
  planId: z.string().nullable(),
  plan: evaluationPlan.nullable(),
  history: z.array(run),
});
export type SkillEvaluationState = z.infer<typeof SkillEvaluationState>;
