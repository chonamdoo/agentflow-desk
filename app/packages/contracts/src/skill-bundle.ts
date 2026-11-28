import { z } from "zod";
import { P45_SKILL_LIMITS, SkillIdSchema, SkillRelPathSchema } from "./p45-skills";

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const GIT_COMMIT_40_RE = /^[0-9a-f]{40}$/;
const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
const TOOL_POLICY_ENTRY_RE = /^[a-z0-9_.:-]{1,128}$/;

export const SkillLockFileEntrySchema = z.strictObject({
  relPath: SkillRelPathSchema,
  sha256: z.string().regex(SHA256_HEX_RE),
  bytes: z.int().nonnegative().max(P45_SKILL_LIMITS.maxSingleSkillFileBytes),
});
export type SkillLockFileEntry = z.infer<typeof SkillLockFileEntrySchema>;

export const SkillLockSourceSchema = z.strictObject({
  path: SkillRelPathSchema,
  baseCommit: z.string().regex(GIT_COMMIT_40_RE),
});
export type SkillLockSource = z.infer<typeof SkillLockSourceSchema>;

export const SkillLockTreeSchema = z.strictObject({
  algo: z.literal("desk-tree-v1"),
  sha256: z.string().regex(SHA256_HEX_RE),
});
export type SkillLockTree = z.infer<typeof SkillLockTreeSchema>;

export const SkillLockBodySchema = z.strictObject({
  algo: z.literal("desk-body-v1"),
  sha256: z.string().regex(SHA256_HEX_RE),
  bytes: z.int().positive().max(P45_SKILL_LIMITS.maxInstructionsBytes),
});
export type SkillLockBody = z.infer<typeof SkillLockBodySchema>;

export const SkillLockProvenanceSchema = z.strictObject({
  origin: z.string().min(1).max(128),
  upstream: z.string().min(1).max(512).nullable(),
});
export type SkillLockProvenance = z.infer<typeof SkillLockProvenanceSchema>;

export const SkillLockReleaseSchema = z.strictObject({
  version: z.string().regex(SEMVER_RE),
  source: SkillLockSourceSchema,
  files: z.array(SkillLockFileEntrySchema).min(1),
  tree: SkillLockTreeSchema,
  body: SkillLockBodySchema,
  toolPolicy: z.array(z.string().regex(TOOL_POLICY_ENTRY_RE)).max(32),
  license: z.string().min(1).max(128),
  provenance: SkillLockProvenanceSchema,
  revoked: z.boolean(),
});
export type SkillLockRelease = z.infer<typeof SkillLockReleaseSchema>;

export const SkillLockSkillSchema = z
  .strictObject({
    id: SkillIdSchema,
    tier: z.literal("desk"),
    releases: z.array(SkillLockReleaseSchema).min(1),
  })
  .superRefine((skill, ctx) => {
    const seen = new Set<string>();
    for (let i = 0; i < skill.releases.length; i += 1) {
      const version = skill.releases[i]?.version;
      if (!version) continue;
      if (seen.has(version)) {
        ctx.addIssue({
          code: "custom",
          path: ["releases", i, "version"],
          message: `Duplicate release version '${version}' for skill '${skill.id}'`,
        });
      }
      seen.add(version);
    }
  });
export type SkillLockSkill = z.infer<typeof SkillLockSkillSchema>;

export const SkillLockSchema = z
  .strictObject({
    schema: z.literal(1),
    skills: z.array(SkillLockSkillSchema),
  })
  .superRefine((lock, ctx) => {
    const seen = new Set<string>();
    for (let i = 0; i < lock.skills.length; i += 1) {
      const id = lock.skills[i]?.id;
      if (!id) continue;
      if (seen.has(id)) {
        ctx.addIssue({
          code: "custom",
          path: ["skills", i, "id"],
          message: `Duplicate skill id '${id}' in lockfile`,
        });
      }
      seen.add(id);
    }
  });
export type SkillLock = z.infer<typeof SkillLockSchema>;

export const SkillInventoryTierSchema = z.enum([
  "kit",
  "desk-release",
  "desk-builtin",
  "bot-local",
]);
export type SkillInventoryTier = z.infer<typeof SkillInventoryTierSchema>;

export const SkillInventoryDigestAlgoSchema = z.enum([
  "af-skill-tree/1",
  "desk-tree-v1",
  "skill-md-sha256",
]);
export type SkillInventoryDigestAlgo = z.infer<typeof SkillInventoryDigestAlgoSchema>;

export const SkillInventoryRecordSchema = z.strictObject({
  tier: SkillInventoryTierSchema,
  id: SkillIdSchema,
  botId: z.string().min(1).max(128).nullable(),
  version: z.string().min(1).max(64).nullable(),
  digest: z.strictObject({
    algo: SkillInventoryDigestAlgoSchema,
    value: z.string().regex(SHA256_HEX_RE),
  }),
  source: z.string().min(1).max(512),
  pinnedAt: z.number().int().nonnegative().nullable(),
  legacy: z.boolean(),
});
export type SkillInventoryRecord = z.infer<typeof SkillInventoryRecordSchema>;
