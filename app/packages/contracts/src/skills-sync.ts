import { z } from "zod";

const nonEmptyTrimmedString = z
  .string()
  .transform((value) => value.trim())
  .pipe(z.string().min(1));

const optionalTrimmedString = z
  .unknown()
  .optional()
  .transform((value) =>
    typeof value === "string" && value.trim().length > 0 ? value.trim() : null,
  );

const optionalFiniteNumber = z
  .unknown()
  .optional()
  .transform((value) => (typeof value === "number" && Number.isFinite(value) ? value : null));

const optionalBooleanTrue = z
  .unknown()
  .optional()
  .transform((value) => value === true);

const optionalPlainString = z
  .unknown()
  .optional()
  .transform((value) => (typeof value === "string" ? value : ""));

const optionalStringList = z
  .unknown()
  .optional()
  .transform((value) =>
    Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [],
  );

export const SkillsSyncAppliedItemSchema = z
  .object({
    name: optionalTrimmedString,
    release: optionalTrimmedString,
    at: optionalTrimmedString,
  })
  .transform((item) => ({
    name: item.name ?? "",
    release: item.release ?? "",
    at: item.at ?? "",
  }));

export type SkillsSyncAppliedItem = z.infer<typeof SkillsSyncAppliedItemSchema>;

export const SkillsSyncRemovedItemSchema = z
  .object({
    release: optionalTrimmedString,
    reason: optionalTrimmedString,
    at: optionalTrimmedString,
  })
  .transform((item) => ({
    release: item.release ?? "",
    reason: item.reason ?? "",
    at: item.at ?? "",
  }));

export type SkillsSyncRemovedItem = z.infer<typeof SkillsSyncRemovedItemSchema>;

export const SkillsSyncRejectedItemSchema = z.union([
  nonEmptyTrimmedString.transform((value) => ({
    release: value,
    reason: value,
  })),
  z
    .object({
      release: optionalTrimmedString,
      name: optionalTrimmedString,
      reason: optionalTrimmedString,
      message: optionalTrimmedString,
      code: optionalTrimmedString,
    })
    .superRefine((item, ctx) => {
      const release = item.release ?? item.name;
      const reason = item.reason ?? item.message;
      if (!release && !reason) {
        ctx.addIssue({
          code: "custom",
          message: "rejected item requires release or reason",
        });
      }
    })
    .transform((item) => {
      const release = item.release ?? item.name ?? "";
      const reason = item.reason ?? item.message ?? release;
      return {
        release: release || reason,
        reason: reason || release,
        ...(item.code ? { code: item.code } : {}),
      };
    }),
]);

export type SkillsSyncRejectedItem = z.infer<typeof SkillsSyncRejectedItemSchema>;

export const SkillsSyncErrorViewSchema = z
  .object({
    code: optionalTrimmedString,
    message: optionalTrimmedString,
    at: optionalTrimmedString,
  })
  .transform((item) => ({
    code: item.code ?? "sync_error",
    message: item.message ?? "스킬 동기화 오류",
    at: item.at ?? "",
  }));

export type SkillsSyncErrorView = z.infer<typeof SkillsSyncErrorViewSchema>;

export const SkillsSyncStatusSchema = z.object({
  enabled: optionalBooleanTrue,
  server: optionalTrimmedString,
  channel: optionalTrimmedString,
  lastAcceptedRevision: optionalFiniteNumber,
  lastSigner: optionalTrimmedString,
  lastSyncAt: optionalTrimmedString,
  state: nonEmptyTrimmedString,
  reason: optionalTrimmedString,
  lastError: z
    .unknown()
    .optional()
    .transform((value) => {
      const parsed = SkillsSyncErrorViewSchema.safeParse(value);
      return parsed.success ? parsed.data : null;
    }),
  ttlMs: optionalFiniteNumber,
  trustedKeys: optionalStringList,
  applied: z
    .unknown()
    .optional()
    .transform((value) =>
      Array.isArray(value)
        ? value
            .map((entry) => SkillsSyncAppliedItemSchema.safeParse(entry))
            .filter((result) => result.success)
            .map((result) => result.data)
        : [],
    ),
  removed: z
    .unknown()
    .optional()
    .transform((value) =>
      Array.isArray(value)
        ? value
            .map((entry) => SkillsSyncRemovedItemSchema.safeParse(entry))
            .filter((result) => result.success)
            .map((result) => result.data)
        : [],
    ),
  rejected: z
    .unknown()
    .optional()
    .transform((value) =>
      Array.isArray(value)
        ? value
            .map((entry) => SkillsSyncRejectedItemSchema.safeParse(entry))
            .filter((result) => result.success)
            .map((result) => result.data)
        : [],
    ),
});

export type SkillsSyncStatus = z.infer<typeof SkillsSyncStatusSchema>;

export const SkillsSyncProposalSchema = z.object({
  botId: nonEmptyTrimmedString,
  botName: optionalTrimmedString,
  skill: nonEmptyTrimmedString,
  pinnedVersion: nonEmptyTrimmedString,
  availableVersion: nonEmptyTrimmedString,
  release: nonEmptyTrimmedString,
});

export type SkillsSyncProposal = z.infer<typeof SkillsSyncProposalSchema>;

export const SkillsSyncProposalsResponseSchema = z.object({
  channel: optionalTrimmedString,
  lastAcceptedRevision: optionalFiniteNumber,
  proposals: z.array(SkillsSyncProposalSchema),
});

export type SkillsSyncProposalsPayload = z.infer<typeof SkillsSyncProposalsResponseSchema>;

export const SkillsSyncRunReportSchema = z.object({
  revision: optionalFiniteNumber,
  applied: z.array(z.string()),
  removed: z.array(z.string()),
  rejected: z.array(SkillsSyncRejectedItemSchema),
  fault: optionalTrimmedString,
});

export type SkillsSyncRunReport = z.infer<typeof SkillsSyncRunReportSchema>;

export const SkillsSyncRunResponseSchema = z.object({
  ran: z.literal(true),
  report: SkillsSyncRunReportSchema,
  status: SkillsSyncStatusSchema,
});

export type SkillsSyncRunResponse = z.infer<typeof SkillsSyncRunResponseSchema>;

export const BotPinnedSkillWithdrawnSchema = z.object({
  reason: nonEmptyTrimmedString,
  replacement: optionalTrimmedString,
});

export type BotPinnedSkillWithdrawn = z.infer<typeof BotPinnedSkillWithdrawnSchema>;

const optionalBotPinnedSkillWithdrawn = z
  .unknown()
  .optional()
  .transform((value): BotPinnedSkillWithdrawn | null => {
    const parsed = BotPinnedSkillWithdrawnSchema.safeParse(value);
    return parsed.success ? parsed.data : null;
  });

export const BotPinnedSkillWireSchema = z
  .object({
    botId: optionalTrimmedString,
    skillId: optionalTrimmedString,
    name: optionalTrimmedString,
    description: optionalPlainString,
    argumentHint: optionalTrimmedString,
    gitCommit: optionalPlainString,
    treeSha256: optionalPlainString,
    version: optionalTrimmedString,
    origin: optionalTrimmedString,
    pinnedBy: optionalTrimmedString,
    pinnedAt: optionalFiniteNumber,
    triggers: optionalStringList,
    allowedTools: optionalStringList,
    instructionsBytes: optionalFiniteNumber,
    withdrawn: optionalBotPinnedSkillWithdrawn,
  })
  .superRefine((item, ctx) => {
    if (!item.skillId && !item.name) {
      ctx.addIssue({
        code: "custom",
        message: "pinned skill requires skillId or name",
      });
    }
  });

export interface BotPinnedSkill {
  readonly botId: string;
  readonly skillId: string;
  readonly name: string;
  readonly description: string;
  readonly argumentHint?: string;
  readonly gitCommit: string;
  readonly treeSha256: string;
  readonly version: string | null;
  readonly origin: string;
  readonly pinnedBy: string;
  readonly pinnedAt: number | null;
  readonly triggers: readonly string[];
  readonly allowedTools: readonly string[];
  readonly instructionsBytes: number;
  readonly withdrawn?: BotPinnedSkillWithdrawn | null;
}

export function normalizeBotPinnedSkillWire(
  raw: unknown,
  fallbackBotId: string,
): BotPinnedSkill | null {
  const parsed = BotPinnedSkillWireSchema.safeParse(raw);
  if (!parsed.success) return null;
  const item = parsed.data;
  const skillId = item.skillId ?? item.name;
  const name = item.name ?? skillId;
  if (!skillId || !name) return null;
  return {
    botId: item.botId ?? fallbackBotId,
    skillId,
    name,
    description: item.description,
    argumentHint: item.argumentHint ?? undefined,
    gitCommit: item.gitCommit,
    treeSha256: item.treeSha256,
    version: item.version,
    origin: item.origin ?? "unknown",
    pinnedBy: item.pinnedBy ?? "unknown",
    pinnedAt: item.pinnedAt,
    triggers: item.triggers,
    allowedTools: item.allowedTools,
    instructionsBytes: item.instructionsBytes ?? 0,
    ...(item.withdrawn ? { withdrawn: item.withdrawn } : {}),
  };
}

export const BotPinnedSkillsListResponseSchema = z
  .object({
    botId: optionalTrimmedString,
    skills: z.array(z.unknown()).optional(),
    items: z.array(z.unknown()).optional(),
  })
  .superRefine((payload, ctx) => {
    if (!Array.isArray(payload.skills) && !Array.isArray(payload.items)) {
      ctx.addIssue({
        code: "custom",
        message: "pinned skills response requires skills or items array",
      });
    }
  });

export const ImportBotSkillZipPayloadSchema = z.object({
  zipBase64: nonEmptyTrimmedString,
  fileName: z.string().min(1).optional(),
  skillId: z.string().min(1).optional(),
});

export type ImportBotSkillZipPayload = z.infer<typeof ImportBotSkillZipPayloadSchema>;

export const ImportBotSkillZipResponseSchema = z.object({
  ok: z.boolean().optional(),
  botId: optionalTrimmedString,
  skill: z.unknown().optional(),
});

export const UnpinBotSkillResponseSchema = z.object({
  ok: z.boolean().optional(),
  removed: z.boolean().optional(),
});

export const SkillScriptFileSchema = z.object({
  relPath: nonEmptyTrimmedString,
  sha256: z.string(),
  bytes: z.number().int().nonnegative(),
});

export type SkillScriptFile = z.infer<typeof SkillScriptFileSchema>;

export const SkillScriptDetailsSchema = z.object({
  skillId: nonEmptyTrimmedString,
  skillName: nonEmptyTrimmedString,
  treeSha256: z.string(),
  files: z.array(SkillScriptFileSchema),
  keptUntil: z.string(),
});

export type SkillScriptDetails = z.infer<typeof SkillScriptDetailsSchema>;

export const InstallBotSkillReleasePayloadSchema = z.object({
  id: nonEmptyTrimmedString,
  version: nonEmptyTrimmedString,
  expectedTreeSha256: z
    .string()
    .trim()
    .regex(/^[0-9a-f]{64}$/i, "expectedTreeSha256 must be a 64-character hex SHA-256 digest"),
});

export type InstallBotSkillReleasePayload = z.infer<typeof InstallBotSkillReleasePayloadSchema>;

export const InstallBotSkillReleaseResponseSchema = z.object({
  ok: z.literal(true),
  botId: nonEmptyTrimmedString,
  skillId: nonEmptyTrimmedString,
  version: nonEmptyTrimmedString,
  treeSha256: nonEmptyTrimmedString,
  toolPolicy: z.unknown().optional(),
  installedAt: z.union([z.number(), z.string()]).optional(),
});

export type InstallBotSkillReleaseResponse = z.infer<typeof InstallBotSkillReleaseResponseSchema>;
