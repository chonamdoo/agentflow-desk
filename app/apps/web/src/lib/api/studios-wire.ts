import { z } from "zod";

const utf8Encoder = new TextEncoder();

export function utf8ByteLength(value: string): number {
  return utf8Encoder.encode(value).byteLength;
}

export const MAX_BACKUP_HTTP_BODY_BYTES = 1024 * 1024;
const MAX_BACKUP_FILES = 2048;
const MAX_BACKUP_FILE_BYTES = 20 * 1024 * 1024;
const MAX_BACKUP_TOTAL_BYTES = 64 * 1024 * 1024;
const MAX_BOT_COMMAND_BYTES = 2000;
export const MAX_BOT_NOTE_BYTES = 500;

const LOWER_SHA256_RE = /^[0-9a-f]{64}$/;
const STUDIO_ID_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const RESERVED_STUDIO_IDS = new Set(["recipes", "vault", "bot"]);

function isValidStudioId(value: string): boolean {
  return STUDIO_ID_RE.test(value) && !RESERVED_STUDIO_IDS.has(value);
}

export function isSafeBackupRelativePath(raw: string): boolean {
  const byteLen = utf8ByteLength(raw);
  if (byteLen === 0 || byteLen > 260) return false;
  if (raw.startsWith("/") || raw.endsWith("/") || raw.includes("\\") || raw.includes("//")) {
    return false;
  }
  for (const ch of raw) {
    const code = ch.codePointAt(0) ?? 0;
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) {
      return false;
    }
  }
  const segments = raw.split("/");
  return segments.every(
    (segment) =>
      segment.length > 0 && segment !== "." && segment !== ".." && !segment.includes(".."),
  );
}

function resilientArray<T extends z.ZodTypeAny>(itemSchema: T) {
  return z.array(z.unknown()).transform((items) => {
    const valid: z.infer<T>[] = [];
    for (const item of items) {
      const parsed = itemSchema.safeParse(item);
      if (parsed.success) {
        valid.push(parsed.data);
      }
    }
    return valid;
  });
}

const LowerSha256Schema = z.string().regex(LOWER_SHA256_RE);

const StudioBackupFileSchema = z.strictObject({
  relativePath: z.string().refine(isSafeBackupRelativePath, "Invalid backup relative path"),
  sizeBytes: z.number().int().min(0).max(MAX_BACKUP_FILE_BYTES),
  sha256: LowerSha256Schema,
  contentBase64: z.string(),
});
export type StudioBackupFile = z.infer<typeof StudioBackupFileSchema>;

export const StudioBackupManifestSchema = z.strictObject({
  schema: z.literal(1),
  kind: z.literal("agentflow.studio.backup_manifest"),
  scopeStudioId: z.string().refine(isValidStudioId, "Invalid scopeStudioId").nullable(),
  createdAt: z.string().datetime({ offset: true }),
  fileCount: z.number().int().min(0).max(MAX_BACKUP_FILES),
  totalBytes: z.number().int().min(0).max(MAX_BACKUP_TOTAL_BYTES),
  files: z.array(StudioBackupFileSchema).max(MAX_BACKUP_FILES),
  manifestSha256: LowerSha256Schema,
});
export type StudioBackupManifest = z.infer<typeof StudioBackupManifestSchema>;

const StudioBackupVerificationErrorSchema = z.object({
  code: z.string().min(1),
  relativePath: z.string().optional(),
  message: z.string(),
});
export type StudioBackupVerificationError = z.infer<typeof StudioBackupVerificationErrorSchema>;

export const StudioBackupVerificationSchema = z.object({
  verification: z.object({
    valid: z.boolean(),
    errors: z.array(StudioBackupVerificationErrorSchema),
    verifiedFileCount: z.number().int().min(0),
    totalBytes: z.number().int().min(0),
    manifestSha256: z.string().nullable(),
  }),
});
export type StudioBackupVerificationResponse = z.infer<typeof StudioBackupVerificationSchema>;

export const StudioBackupBundleSchema = z.object({
  bundle: z.object({
    studios: z.array(z.unknown()),
    generatedAt: z.string(),
  }),
});
export type StudioBackupBundleResponse = z.infer<typeof StudioBackupBundleSchema>;

const BotApproveSignOffWireSchema = z
  .object({
    decision: z.string(),
    reviewer: z.string(),
    note: z.string().nullable().optional(),
    artifactSha256: z.string(),
    signedAt: z.string(),
    confirmedHuman: z.boolean(),
  })
  .passthrough();

const GpuiSignOffWireSchema = z
  .object({
    signedOff: z.boolean(),
    reviewer: z.string().default(""),
    note: z.string().nullable().optional(),
    signedOffAt: z.string().default(""),
  })
  .passthrough();

const StudioSignOffWireSchema = z.union([BotApproveSignOffWireSchema, GpuiSignOffWireSchema]);
export type StudioSignOffWire = z.infer<typeof StudioSignOffWireSchema>;

const StudioDeliverableWireSchema = z
  .object({
    id: z.string().optional(),
    artifactId: z.string().optional(),
    studioId: z.string().default(""),
    sessionId: z.string().optional(),
    title: z.string().optional(),
    filename: z.string().default(""),
    kind: z.string().default("deliverable"),
    mimeType: z.string().default("application/octet-stream"),
    sizeBytes: z.number().int().min(0).default(0),
    sha256: z.string().default(""),
    contentBase64: z.string().optional(),
    verificationStatus: z.string().default("pending"),
    verified: z.boolean().optional(),
    unverifiedReason: z.string().nullable().optional(),
    signOffHistory: resilientArray(StudioSignOffWireSchema).default([]),
    signOff: StudioSignOffWireSchema.optional(),
    storageKey: z.string().optional(),
    createdAt: z.string().default(""),
    updatedAt: z.string().default(""),
  })
  .passthrough()
  .refine(
    (item) =>
      (typeof item.id === "string" && item.id.length > 0) ||
      (typeof item.artifactId === "string" && item.artifactId.length > 0),
    "Deliverable requires id or artifactId",
  );
export type StudioDeliverableWire = z.infer<typeof StudioDeliverableWireSchema>;

const StudioSessionWireSchema = z
  .object({
    id: z.string(),
    studioId: z.string().default(""),
    title: z.string().default(""),
    status: z.string().default("idle"),
    model: z.string().default(""),
    provider: z.string().default(""),
    effort: z.string().default("medium"),
    contextUsedPct: z.number().nullable().optional(),
    activeCount: z.number().int().min(0).default(0),
    createdAt: z.string().optional(),
    updatedAt: z.string().default(""),
  })
  .passthrough();
export type StudioSessionWire = z.infer<typeof StudioSessionWireSchema>;

const StudioWireSchema = z
  .object({
    id: z.string(),
    name: z.string().default(""),
    category: z.string().default("custom"),
    description: z.string().default(""),
    channelCount: z.number().int().min(0).default(0),
    tags: z.array(z.string()).default([]),
    sessions: resilientArray(StudioSessionWireSchema).default([]),
    deliverables: resilientArray(StudioDeliverableWireSchema).default([]),
    createdAt: z.string().optional(),
    updatedAt: z.string().optional(),
  })
  .passthrough();
export type StudioWire = z.infer<typeof StudioWireSchema>;

export const StudioListSchema = z.object({
  studios: resilientArray(StudioWireSchema),
});
export type StudioListResponse = z.infer<typeof StudioListSchema>;

const StudioRecipeWireSchema = z
  .object({
    recipeId: z.string().optional(),
    id: z.string().optional(),
    name: z.string().default(""),
    category: z.string().default("custom"),
    description: z.string().default(""),
    targetPlatforms: z.array(z.string()).default([]),
    locales: z.array(z.string()).default([]),
    pipelineStages: z.array(z.string()).default([]),
    artifactTemplates: z.array(z.unknown()).optional(),
    qaChecks: z.array(z.string()).optional(),
    builtIn: z.boolean().optional(),
    isBuiltIn: z.boolean().optional(),
    updatedAt: z.string().optional(),
    createdAt: z.string().optional(),
  })
  .passthrough();
export type StudioRecipeWire = z.infer<typeof StudioRecipeWireSchema>;

export const StudioRecipeListSchema = z.object({
  recipes: resilientArray(StudioRecipeWireSchema),
  totalCount: z.number().int().min(0).optional(),
});
export type StudioRecipeListResponse = z.infer<typeof StudioRecipeListSchema>;

export const StudioRecipeImportSchema = z.strictObject({
  recipeId: z.string().trim().min(1).max(128).optional(),
  name: z.string().trim().min(1).max(160),
  category: z.string().trim().min(1).max(64),
  description: z.string().trim().min(1).max(2000),
  targetPlatforms: z.array(z.string().trim().min(1)).min(1),
  locales: z.array(z.string().trim().min(1)).min(1),
  pipelineStages: z.array(z.string().trim().min(1)).min(1),
  artifactTemplates: z.array(z.unknown()).optional(),
});
export type ImportableStudioRecipe = z.infer<typeof StudioRecipeImportSchema>;

export const StudioRecipeImportResponseSchema = z.object({
  recipe: StudioRecipeWireSchema,
});
export type StudioRecipeImportResponse = z.infer<typeof StudioRecipeImportResponseSchema>;

function extractImportableRecipe(raw: unknown): unknown {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return raw;
  }
  const obj = raw as Record<string, unknown>;
  if (
    "bundle" in obj &&
    obj.bundle &&
    typeof obj.bundle === "object" &&
    !Array.isArray(obj.bundle) &&
    "recipe" in obj.bundle
  ) {
    return (obj.bundle as Record<string, unknown>).recipe;
  }
  if (
    "recipe" in obj &&
    obj.recipe &&
    typeof obj.recipe === "object" &&
    !Array.isArray(obj.recipe)
  ) {
    return obj.recipe;
  }
  return obj;
}

export function pickImportableRecipeFields(raw: unknown): ImportableStudioRecipe {
  const candidate = extractImportableRecipe(raw);
  if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) {
    return StudioRecipeImportSchema.parse(candidate);
  }
  const obj = candidate as Record<string, unknown>;
  const picked: Record<string, unknown> = {
    name: obj.name,
    category: obj.category,
    description: obj.description,
    targetPlatforms: obj.targetPlatforms,
    locales: obj.locales,
    pipelineStages: obj.pipelineStages,
  };
  if (typeof obj.recipeId === "string" && obj.recipeId.trim().length > 0) {
    picked.recipeId = obj.recipeId.trim();
  } else if (typeof obj.id === "string" && obj.id.trim().length > 0) {
    picked.recipeId = obj.id.trim();
  }
  if (obj.artifactTemplates !== undefined) {
    picked.artifactTemplates = obj.artifactTemplates;
  }
  return StudioRecipeImportSchema.parse(picked);
}

export const StudioBotCommandRequestSchema = z.strictObject({
  command: z
    .string()
    .refine((value) => value.trim().length > 0, "Command is required")
    .refine(
      (value) => utf8ByteLength(value) <= MAX_BOT_COMMAND_BYTES,
      "Command exceeds 2000 bytes",
    ),
  confirmedHuman: z.boolean().optional(),
  expectedSha256: LowerSha256Schema.optional(),
  note: z
    .string()
    .refine((value) => value.trim().length > 0, "Note must not be empty")
    .refine((value) => utf8ByteLength(value) <= MAX_BOT_NOTE_BYTES, "Note exceeds 500 bytes")
    .nullable()
    .optional(),
});
export type StudioBotCommandRequest = z.infer<typeof StudioBotCommandRequestSchema>;

const StudioBotRecipesResponseSchema = z.object({
  verb: z.literal("recipes"),
  mutating: z.literal(false),
  recipes: resilientArray(StudioRecipeWireSchema),
});

const StudioBotCreateResponseSchema = z.object({
  verb: z.literal("create"),
  mutating: z.literal(true),
  recipeId: z.string(),
  studio: StudioWireSchema,
  locales: z.array(z.string()),
  platforms: z.array(z.string()),
});

const StudioBotRunResponseSchema = z.object({
  verb: z.literal("run"),
  mutating: z.literal(true),
  studioId: z.string(),
  session: StudioSessionWireSchema,
  artifacts: resilientArray(StudioDeliverableWireSchema),
});

const StudioBotStatusAllSchema = z.object({
  verb: z.literal("status"),
  mutating: z.literal(false),
  studios: resilientArray(StudioWireSchema),
});

const StudioBotStatusStudioSchema = z.object({
  verb: z.literal("status"),
  mutating: z.literal(false),
  studio: StudioWireSchema,
  sessions: resilientArray(StudioSessionWireSchema),
});

const StudioBotStatusSessionSchema = z.object({
  verb: z.literal("status"),
  mutating: z.literal(false),
  studio: StudioWireSchema,
  session: StudioSessionWireSchema,
});

const StudioBotStatusResponseSchema = z.union([
  StudioBotStatusStudioSchema,
  StudioBotStatusSessionSchema,
  StudioBotStatusAllSchema,
]);

const StudioBotVaultResponseSchema = z.object({
  verb: z.literal("vault"),
  mutating: z.literal(false),
  items: resilientArray(StudioDeliverableWireSchema),
});

const StudioBotApproveResponseSchema = z.object({
  verb: z.literal("approve"),
  mutating: z.literal(true),
  deliverable: StudioDeliverableWireSchema,
});

export const StudioBotCommandResponseSchema = z
  .discriminatedUnion("verb", [
    StudioBotRecipesResponseSchema,
    StudioBotCreateResponseSchema,
    StudioBotRunResponseSchema,
    StudioBotVaultResponseSchema,
    StudioBotApproveResponseSchema,
    z.object({
      verb: z.literal("status"),
      mutating: z.literal(false),
      studios: resilientArray(StudioWireSchema).optional(),
      studio: StudioWireSchema.optional(),
      sessions: resilientArray(StudioSessionWireSchema).optional(),
      session: StudioSessionWireSchema.optional(),
    }),
  ])
  .superRefine((value, ctx) => {
    if (value.verb === "status") {
      const parsed = StudioBotStatusResponseSchema.safeParse(value);
      if (!parsed.success) {
        ctx.addIssue({
          code: z.ZodIssueCode.custom,
          message: "Invalid status response shape",
        });
      }
    }
  });

export type StudioBotStatusResponse = z.infer<typeof StudioBotStatusResponseSchema>;
export type StudioBotCommandResponse =
  | z.infer<typeof StudioBotRecipesResponseSchema>
  | z.infer<typeof StudioBotCreateResponseSchema>
  | z.infer<typeof StudioBotRunResponseSchema>
  | StudioBotStatusResponse
  | z.infer<typeof StudioBotVaultResponseSchema>
  | z.infer<typeof StudioBotApproveResponseSchema>;
