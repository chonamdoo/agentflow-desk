import { z } from "zod";

export const P45_SKILL_LIMITS = {
  maxCatalogSkillsPerBot: 256,
  maxDiscoveryIndexBytes: 32_768,
  maxNameBytes: 64,
  maxDescriptionBytes: 240,
  maxTriggersPerSkill: 8,
  maxTriggerBytes: 48,
  maxFrontmatterBytes: 4_096,
  maxInstructionsBytes: 32_768,
  maxActiveSkillsPerRun: 12,
  defaultActivationBudgetBytes: 65_536,
  maxActivationBudgetBytes: 102_400,
  maxReferenceReadBytes: 16_384,
  maxReferenceReadsPerRun: 32,
  maxFilesPerSkillTree: 128,
  maxSingleSkillFileBytes: 4_194_304,
  maxScriptArgBytes: 32_768,
  maxScriptTotalArgBytes: 131_072,
  maxScriptTimeoutMs: 600_000,
  maxScriptOutputBytes: 1_048_576,
} as const;

export const PROGRESSIVE_SKILL_META_TOOLS = [
  "skill_search",
  "skill_activate",
  "skill_read_reference",
  "skill_run_script",
] as const;

export type ProgressiveSkillMetaTool = (typeof PROGRESSIVE_SKILL_META_TOOLS)[number];

const skillUtf8Bytes = (value: string) => new TextEncoder().encode(value).length;

export const SkillIdSchema = z.string().regex(/^[a-z0-9][a-z0-9-]{0,62}[a-z0-9]?$/);

export const SkillRelPathSchema = z
  .string()
  .min(1)
  .max(256)
  .regex(/^(?!\/)(?![A-Za-z]:)(?!.*(^|\/)\.\.(\/|$))(?!.*\\)[^\0]+$/);

export const SkillFileRoleSchema = z.enum(["skill_md", "reference", "script", "asset"]);
export type SkillFileRole = z.infer<typeof SkillFileRoleSchema>;

export const SkillOriginSchema = z.enum(["owner", "imported", "plugin"]);
export type SkillOrigin = z.infer<typeof SkillOriginSchema>;

export const SkillManifestEntrySchema = z.strictObject({
  relPath: SkillRelPathSchema,
  role: SkillFileRoleSchema,
  sha256: z.string().regex(/^[0-9a-f]{64}$/),
  bytes: z.number().int().min(0).max(P45_SKILL_LIMITS.maxSingleSkillFileBytes),
  inert: z.boolean(),
});
export type SkillManifestEntry = z.infer<typeof SkillManifestEntrySchema>;

export const SkillFrontmatterMetadataSchema = z.strictObject({
  name: z
    .string()
    .min(1)
    .refine(
      (v) => v.trim().length > 0 && skillUtf8Bytes(v) <= P45_SKILL_LIMITS.maxNameBytes,
      "Invalid skill name",
    ),
  description: z
    .string()
    .min(1)
    .refine(
      (v) => v.trim().length > 0 && skillUtf8Bytes(v) <= P45_SKILL_LIMITS.maxDescriptionBytes,
      "Invalid skill description",
    ),
  triggers: z
    .array(
      z
        .string()
        .min(1)
        .refine(
          (v) => v.trim().length > 0 && skillUtf8Bytes(v) <= P45_SKILL_LIMITS.maxTriggerBytes,
          "Invalid skill trigger",
        ),
    )
    .max(P45_SKILL_LIMITS.maxTriggersPerSkill)
    .default([]),
  allowedTools: z
    .array(z.string().regex(/^[a-z0-9_.:-]{1,128}$/))
    .max(32)
    .default([]),
  version: z.string().min(1).max(32).optional(),
});
export type SkillFrontmatterMetadata = z.infer<typeof SkillFrontmatterMetadataSchema>;

export const SkillMetadataV1Schema = z.strictObject({
  skillId: SkillIdSchema,
  name: z
    .string()
    .min(1)
    .refine((v) => skillUtf8Bytes(v) <= P45_SKILL_LIMITS.maxNameBytes),
  description: z
    .string()
    .min(1)
    .refine((v) => skillUtf8Bytes(v) <= P45_SKILL_LIMITS.maxDescriptionBytes),
  triggers: z.array(z.string().min(1)).max(P45_SKILL_LIMITS.maxTriggersPerSkill),
  allowedTools: z.array(z.string().regex(/^[a-z0-9_.:-]{1,128}$/)).max(32),
  version: z.string().min(1).max(32).optional(),
  gitCommit: z.string().regex(/^[0-9a-f]{40}$/),
  treeSha256: z.string().regex(/^[0-9a-f]{64}$/),
  instructionsBytes: z.number().int().min(1).max(P45_SKILL_LIMITS.maxInstructionsBytes),
  referenceCount: z.number().int().min(0).max(P45_SKILL_LIMITS.maxFilesPerSkillTree),
  scriptCount: z.number().int().min(0).max(P45_SKILL_LIMITS.maxFilesPerSkillTree),
  origin: SkillOriginSchema,
});
export type SkillMetadataV1 = z.infer<typeof SkillMetadataV1Schema>;

export const SkillStage1DiscoveryEntrySchema = z.strictObject({
  skillId: SkillIdSchema,
  name: z.string().min(1),
  description: z.string().min(1),
  triggers: z.array(z.string().min(1)),
});

export const SkillStage1DiscoveryViewSchema = z.strictObject({
  totalPinnedSkills: z.number().int().min(0),
  includedCount: z.number().int().min(0),
  truncated: z.boolean(),
  indexBytes: z.number().int().min(0).max(P45_SKILL_LIMITS.maxDiscoveryIndexBytes),
  indexSha256: z.string().regex(/^[0-9a-f]{64}$/),
  formattedIndex: z.string(),
  entries: z.array(SkillStage1DiscoveryEntrySchema),
});
export type SkillStage1DiscoveryView = z.infer<typeof SkillStage1DiscoveryViewSchema>;

export const SkillStage2ActivateResultSchema = z.discriminatedUnion("status", [
  z.strictObject({
    status: z.literal("activated"),
    skillId: SkillIdSchema,
    seq: z.number().int().min(1),
    treeSha256: z.string().regex(/^[0-9a-f]{64}$/),
    instructionsMd: z.string(),
    instructionsBytes: z.number().int().min(1),
    availableReferences: z.array(SkillRelPathSchema),
    availableScripts: z.array(
      z.strictObject({
        relPath: SkillRelPathSchema,
        sha256: z.string().regex(/^[0-9a-f]{64}$/),
        executableApproved: z.boolean(),
      }),
    ),
    budgetRemainingBytes: z.number().int().min(0),
    alreadyActive: z.boolean(),
  }),
  z.strictObject({
    status: z.literal("refused"),
    code: z.enum([
      "E_SKILL_NOT_PINNED",
      "E_SKILL_PIN_MISMATCH",
      "E_SKILL_BUDGET_EXCEEDED",
      "E_SKILL_MAX_ACTIVE",
      "E_SKILL_ENCODING",
      "E_SKILL_SECRET_DETECTED",
      "E_ESTOP",
    ]),
  }),
]);
export type SkillStage2ActivateResult = z.infer<typeof SkillStage2ActivateResultSchema>;

export const SkillStage3ReferenceResultSchema = z.discriminatedUnion("status", [
  z.strictObject({
    status: z.literal("loaded"),
    skillId: SkillIdSchema,
    relPath: SkillRelPathSchema,
    sha256: z.string().regex(/^[0-9a-f]{64}$/),
    content: z.string(),
    truncated: z.boolean(),
    outputRef: z.string().nullable(),
    tainted: z.boolean(),
  }),
  z.strictObject({
    status: z.literal("refused"),
    code: z.enum([
      "E_SKILL_NOT_ACTIVATED",
      "E_REF_OUTSIDE_REFERENCES_DIR",
      "E_REF_NOT_IN_MANIFEST",
      "E_SKILL_PIN_MISMATCH",
      "E_REF_SYMLINK_FORBIDDEN",
      "E_REF_READ_LIMIT",
      "E_SKILL_ENCODING",
      "E_ESTOP",
    ]),
  }),
]);
export type SkillStage3ReferenceResult = z.infer<typeof SkillStage3ReferenceResultSchema>;

export const SkillStage3ScriptResultSchema = z.discriminatedUnion("status", [
  z.strictObject({
    status: z.literal("executed"),
    skillId: SkillIdSchema,
    relPath: SkillRelPathSchema,
    scriptSha256: z.string().regex(/^[0-9a-f]{64}$/),
    exitCode: z.number().int().nullable(),
    stdoutRef: z.string(),
    timedOut: z.boolean(),
  }),
  z.strictObject({
    status: z.literal("refused"),
    code: z.enum([
      "E_SKILL_NOT_ACTIVATED",
      "E_SCRIPT_OUTSIDE_SCRIPTS_DIR",
      "E_SCRIPT_NOT_IN_MANIFEST",
      "E_SCRIPT_INERT_UNAPPROVED",
      "E_SKILL_SCRIPT_CHANGED",
      "E_POLICY_DENIED",
      "E_APPROVAL_REQUIRED",
      "E_SCRIPT_ARG_INVALID",
      "E_WF_CODE_IN_REPO",
      "E_ESTOP",
    ]),
  }),
]);
export type SkillStage3ScriptResult = z.infer<typeof SkillStage3ScriptResultSchema>;
