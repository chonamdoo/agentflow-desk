import { z } from "zod";

export const STUDIO_CATEGORIES = [
  "shorts",
  "longform",
  "blog_cardnews",
  "sns_marketing",
  "research_ops",
  "development",
  "custom",
] as const;

export type StudioCategory = (typeof STUDIO_CATEGORIES)[number];

export const StudioCategorySchema = z.enum(STUDIO_CATEGORIES);

export const STUDIO_SESSION_STATUSES = [
  "idle",
  "running",
  "needs_review",
  "stopped",
  "failed",
] as const;

export type StudioSessionStatus = (typeof STUDIO_SESSION_STATUSES)[number];

export const StudioSessionStatusSchema = z.enum(STUDIO_SESSION_STATUSES);

export const STUDIO_EFFORT_LEVELS = ["low", "medium", "high"] as const;

export type StudioEffortLevel = (typeof STUDIO_EFFORT_LEVELS)[number];

export const StudioEffortSchema = z.enum(STUDIO_EFFORT_LEVELS);

export const STUDIO_PALETTE_KEYS = [
  "sunset",
  "ocean",
  "forest",
  "berry",
  "slate",
  "violet",
  "stone",
] as const;

export type StudioPaletteKey = (typeof STUDIO_PALETTE_KEYS)[number];

export const StudioPaletteKeySchema = z.enum(STUDIO_PALETTE_KEYS);

export const VISUAL_EVIDENCE_ALLOWED_MIMES = ["image/png", "image/jpeg", "image/webp"] as const;

export type VisualEvidenceMime = (typeof VISUAL_EVIDENCE_ALLOWED_MIMES)[number];

export const VisualEvidenceMimeSchema = z.enum(VISUAL_EVIDENCE_ALLOWED_MIMES);

export const DELIVERABLE_KINDS = [
  "criteria",
  "receipt",
  "history",
  "script",
  "storyboard",
  "report",
  "media",
  "data",
  "other",
] as const;

export type DeliverableKind = (typeof DELIVERABLE_KINDS)[number];

export const DeliverableKindSchema = z.enum(DELIVERABLE_KINDS);

export const DELIVERABLE_ALLOWED_MIMES = [
  "text/markdown",
  "text/plain",
  "application/json",
  "text/csv",
  "application/pdf",
  "image/png",
  "image/jpeg",
  "image/webp",
] as const;

export type DeliverableMime = (typeof DELIVERABLE_ALLOWED_MIMES)[number];

export const DeliverableMimeSchema = z.enum(DELIVERABLE_ALLOWED_MIMES);

export const VERIFICATION_STATUSES = ["verified", "unverified", "recheck_requested"] as const;

export type VerificationStatus = (typeof VERIFICATION_STATUSES)[number];

export const VerificationStatusSchema = z.enum(VERIFICATION_STATUSES);

export const MAX_VISUAL_EVIDENCE_BYTES = 10 * 1024 * 1024;
export const MAX_ARTIFACT_BYTES = 16 * 1024 * 1024;
export const MAX_CATALOG_BYTES = 16 * 1024 * 1024;
export const MAX_STUDIOS = 200;
export const MAX_SESSIONS_PER_STUDIO = 200;
export const MAX_ARTIFACTS_PER_STUDIO = 500;
export const MAX_EVIDENCE_PER_SESSION = 64;
export const MAX_TOTAL_EVIDENCE = MAX_STUDIOS * MAX_EVIDENCE_PER_SESSION;
export const MAX_SIGN_OFF_HISTORY = 50;

const STUDIO_ID_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const STORAGE_KEY_RE = /^[a-z0-9][a-z0-9._-]{0,160}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const WINDOWS_DRIVE_RE = /^[a-zA-Z]:/;
const SAFE_FILENAME_CHARS_RE =
  /^[A-Za-z0-9_\uAC00-\uD7A3\u3040-\u30FF\u4E00-\u9FFF][A-Za-z0-9\uAC00-\uD7A3\u3040-\u30FF\u4E00-\u9FFF._ ()-]{0,127}$/;
const BASE64_BODY_RE = /^[A-Za-z0-9+/]+={0,2}$/;
const SAFE_THUMBNAIL_DATA_URL_RE = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+=*$/;

export function hasControlChars(value: string, allowNewlines = false): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code === 0x7f) return true;
    if (code < 0x20) {
      if (allowNewlines && (code === 0x09 || code === 0x0a || code === 0x0d)) {
        continue;
      }
      return true;
    }
  }
  return false;
}

export function normalizeSafeFilename(raw: string): string {
  return raw.normalize("NFC");
}

export function isSafeFilename(raw: string): boolean {
  const normalized = normalizeSafeFilename(raw);
  if (!normalized || normalized !== normalized.trim()) return false;
  if (normalized.length > 128) return false;
  if (hasControlChars(normalized)) return false;
  if (normalized.includes("/") || normalized.includes("\\") || normalized.includes("..")) {
    return false;
  }
  if (normalized.startsWith(".") || normalized.endsWith(".") || WINDOWS_DRIVE_RE.test(normalized)) {
    return false;
  }
  return SAFE_FILENAME_CHARS_RE.test(normalized);
}

export function isAllowedVisualEvidenceMime(value: string): value is VisualEvidenceMime {
  return (VISUAL_EVIDENCE_ALLOWED_MIMES as readonly string[]).includes(value);
}

export function isAllowedDeliverableMime(value: string): value is DeliverableMime {
  return (DELIVERABLE_ALLOWED_MIMES as readonly string[]).includes(value);
}

export function matchesVisualMagicBytes(mime: VisualEvidenceMime, bytes: Uint8Array): boolean {
  if (mime === "image/png") {
    return (
      bytes.length >= 8 &&
      bytes[0] === 0x89 &&
      bytes[1] === 0x50 &&
      bytes[2] === 0x4e &&
      bytes[3] === 0x47 &&
      bytes[4] === 0x0d &&
      bytes[5] === 0x0a &&
      bytes[6] === 0x1a &&
      bytes[7] === 0x0a
    );
  }
  if (mime === "image/jpeg") {
    return bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff;
  }
  if (mime === "image/webp") {
    return (
      bytes.length >= 12 &&
      bytes[0] === 0x52 &&
      bytes[1] === 0x49 &&
      bytes[2] === 0x46 &&
      bytes[3] === 0x46 &&
      bytes[8] === 0x57 &&
      bytes[9] === 0x45 &&
      bytes[10] === 0x42 &&
      bytes[11] === 0x50
    );
  }
  return false;
}

const RESERVED_STUDIO_IDS = new Set(["recipes", "vault", "bot"]);

export const StudioIdSchema = z
  .string()
  .regex(STUDIO_ID_RE, "Identifier must match ^[a-z0-9][a-z0-9_-]{0,63}$")
  .refine((id) => !RESERVED_STUDIO_IDS.has(id), "Identifier uses a reserved studio route name");

export const SafeStorageKeySchema = z
  .string()
  .regex(STORAGE_KEY_RE, "Invalid storage key")
  .refine((v) => !v.includes("..") && !v.startsWith("."), "Invalid storage key");

export const SafeFilenameSchema = z
  .string()
  .transform((v) => normalizeSafeFilename(v.trim()))
  .refine((v) => isSafeFilename(v), "Filename contains forbidden path or control characters");

function singleLineText(min: number, max: number) {
  return z
    .string()
    .trim()
    .min(min)
    .max(max)
    .refine((v) => !hasControlChars(v), "Text must not contain control characters");
}

function multiLineText(min: number, max: number) {
  return z
    .string()
    .trim()
    .min(min)
    .max(max)
    .refine((v) => !hasControlChars(v, true), "Text must not contain control characters");
}

export const SafeThumbnailUrlSchema = z
  .string()
  .max(4096)
  .refine(
    (value) => !hasControlChars(value) && SAFE_THUMBNAIL_DATA_URL_RE.test(value),
    "Thumbnail must be a base64 PNG, JPEG, or WebP data URL",
  );

export const HumanSignOffRecordSchema = z
  .object({
    decision: z.enum(["approved", "recheck_requested"]),
    reviewer: singleLineText(1, 120),
    note: multiLineText(1, 500).optional(),
    artifactSha256: z.string().regex(SHA256_HEX_RE),
    signedAt: z.string().datetime(),
    confirmedHuman: z.literal(true),
  })
  .strict();

export type HumanSignOffRecord = z.infer<typeof HumanSignOffRecordSchema>;

export const VisualEvidenceItemSchema = z
  .object({
    id: StudioIdSchema,
    studioId: StudioIdSchema,
    sessionId: StudioIdSchema,
    filename: SafeFilenameSchema,
    mimeType: VisualEvidenceMimeSchema,
    sizeBytes: z.number().int().positive().max(MAX_VISUAL_EVIDENCE_BYTES),
    sha256: z.string().regex(SHA256_HEX_RE),
    caption: multiLineText(1, 300).optional(),
    timestampLabel: singleLineText(1, 64).optional(),
    gridPosition: z
      .number()
      .int()
      .min(0)
      .max(MAX_EVIDENCE_PER_SESSION - 1)
      .optional(),
    storageKey: SafeStorageKeySchema,
    createdAt: z.string().datetime(),
  })
  .strict();

export type VisualEvidenceItem = z.infer<typeof VisualEvidenceItemSchema>;

export const DeliverableArtifactSchema = z
  .object({
    id: StudioIdSchema,
    studioId: StudioIdSchema,
    sessionId: StudioIdSchema.optional(),
    filename: SafeFilenameSchema,
    kind: DeliverableKindSchema,
    mimeType: DeliverableMimeSchema,
    sizeBytes: z.number().int().nonnegative().max(MAX_ARTIFACT_BYTES),
    sha256: z.string().regex(SHA256_HEX_RE),
    verificationStatus: VerificationStatusSchema,
    verified: z.boolean(),
    unverifiedReason: multiLineText(1, 500).nullable(),
    signOffHistory: z.array(HumanSignOffRecordSchema).max(MAX_SIGN_OFF_HISTORY),
    storageKey: SafeStorageKeySchema,
    createdAt: z.string().datetime(),
    updatedAt: z.string().datetime(),
  })
  .strict()
  .superRefine((item, ctx) => {
    if (item.verified) {
      if (item.verificationStatus !== "verified") {
        ctx.addIssue({
          code: "custom",
          path: ["verificationStatus"],
          message: "Verified deliverable must have verificationStatus='verified'",
        });
      }
      if (item.unverifiedReason !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["unverifiedReason"],
          message: "Verified deliverable cannot carry an unverifiedReason",
        });
      }
      const latest = item.signOffHistory.at(-1);
      if (
        latest?.decision !== "approved" ||
        latest.confirmedHuman !== true ||
        latest.artifactSha256 !== item.sha256
      ) {
        ctx.addIssue({
          code: "custom",
          path: ["signOffHistory"],
          message:
            "Verified deliverable requires a matching human approval sign-off bound to sha256",
        });
      }
    } else if (item.verificationStatus === "verified") {
      ctx.addIssue({
        code: "custom",
        path: ["verified"],
        message: "verificationStatus='verified' requires verified=true",
      });
    }
  });

export type DeliverableArtifact = z.infer<typeof DeliverableArtifactSchema>;

export const StudioSessionSchema = z
  .object({
    id: StudioIdSchema,
    studioId: StudioIdSchema,
    title: singleLineText(1, 160),
    status: StudioSessionStatusSchema,
    model: singleLineText(1, 100),
    provider: singleLineText(1, 60),
    effort: StudioEffortSchema,
    contextUsedPct: z.number().min(0).max(100),
    activeCount: z.number().int().nonnegative().max(1000),
    deskSessionId: singleLineText(1, 120).optional(),
    afRunId: singleLineText(1, 120).optional(),
    createdAt: z.string().datetime(),
    updatedAt: z.string().datetime(),
  })
  .strict();

export type StudioSession = z.infer<typeof StudioSessionSchema>;

export const StudioChannelSchema = z
  .object({
    id: StudioIdSchema,
    name: singleLineText(1, 120),
    category: StudioCategorySchema,
    description: multiLineText(1, 500),
    isTemplate: z.boolean(),
    templateKey: StudioIdSchema.optional(),
    thumbnailDataUrl: SafeThumbnailUrlSchema.nullable(),
    thumbnailPalette: StudioPaletteKeySchema,
    channelCount: z.number().int().nonnegative().max(1000),
    activeCount: z.number().int().nonnegative().max(1000),
    tags: z.array(singleLineText(1, 40)).max(20),
    lastActiveAt: z.string().datetime(),
    createdAt: z.string().datetime(),
    updatedAt: z.string().datetime(),
  })
  .strict();

export type StudioChannel = z.infer<typeof StudioChannelSchema>;

export const StudioCatalogSchema = z
  .object({
    schema: z.literal(1),
    studios: z.array(StudioChannelSchema).max(MAX_STUDIOS),
    sessions: z.array(StudioSessionSchema).max(MAX_STUDIOS * MAX_SESSIONS_PER_STUDIO),
    deliverables: z.array(DeliverableArtifactSchema).max(MAX_STUDIOS * MAX_ARTIFACTS_PER_STUDIO),
    evidence: z.array(VisualEvidenceItemSchema).max(MAX_TOTAL_EVIDENCE),
  })
  .strict();

export type StudioCatalog = z.infer<typeof StudioCatalogSchema>;

export const CreateStudioRequestSchema = z
  .object({
    id: StudioIdSchema.optional(),
    name: singleLineText(1, 120),
    category: StudioCategorySchema.default("custom"),
    description: multiLineText(1, 500),
    channelCount: z.number().int().nonnegative().max(1000).default(1),
    thumbnailDataUrl: SafeThumbnailUrlSchema.nullable().optional(),
    thumbnailPalette: StudioPaletteKeySchema.optional(),
    tags: z.array(singleLineText(1, 40)).max(20).default([]),
  })
  .strict();

export type CreateStudioRequest = z.infer<typeof CreateStudioRequestSchema>;

export const UpdateStudioRequestSchema = z
  .object({
    name: singleLineText(1, 120).optional(),
    category: StudioCategorySchema.optional(),
    description: multiLineText(1, 500).optional(),
    channelCount: z.number().int().nonnegative().max(1000).optional(),
    thumbnailDataUrl: SafeThumbnailUrlSchema.nullable().optional(),
    thumbnailPalette: StudioPaletteKeySchema.optional(),
    tags: z.array(singleLineText(1, 40)).max(20).optional(),
  })
  .strict();

export type UpdateStudioRequest = z.infer<typeof UpdateStudioRequestSchema>;

export const CreateStudioSessionRequestSchema = z
  .object({
    id: StudioIdSchema.optional(),
    title: singleLineText(1, 160),
    status: StudioSessionStatusSchema.default("idle"),
    model: singleLineText(1, 100),
    provider: singleLineText(1, 60),
    effort: StudioEffortSchema.default("medium"),
    contextUsedPct: z.number().min(0).max(100).default(0),
    activeCount: z.number().int().nonnegative().max(1000).default(0),
    deskSessionId: singleLineText(1, 120).optional(),
    afRunId: singleLineText(1, 120).optional(),
  })
  .strict();

export type CreateStudioSessionRequest = z.infer<typeof CreateStudioSessionRequestSchema>;

export const UpdateStudioSessionRequestSchema = z
  .object({
    title: singleLineText(1, 160).optional(),
    status: StudioSessionStatusSchema.optional(),
    model: singleLineText(1, 100).optional(),
    provider: singleLineText(1, 60).optional(),
    effort: StudioEffortSchema.optional(),
    contextUsedPct: z.number().min(0).max(100).optional(),
    activeCount: z.number().int().nonnegative().max(1000).optional(),
  })
  .strict();

export type UpdateStudioSessionRequest = z.infer<typeof UpdateStudioSessionRequestSchema>;

export const Base64DataSchema = z
  .string()
  .min(1)
  .refine((v) => v.length % 4 === 0 && BASE64_BODY_RE.test(v), "Invalid base64 payload");

export const RegisterDeliverableRequestSchema = z
  .object({
    id: StudioIdSchema.optional(),
    sessionId: StudioIdSchema.optional(),
    filename: SafeFilenameSchema,
    kind: DeliverableKindSchema.default("other"),
    mimeType: DeliverableMimeSchema.default("text/plain"),
    contentBase64: Base64DataSchema,
    unverifiedReason: multiLineText(1, 500).nullable().optional(),
  })
  .strict();

export type RegisterDeliverableRequest = z.infer<typeof RegisterDeliverableRequestSchema>;

export const AttachVisualEvidenceRequestSchema = z
  .object({
    id: StudioIdSchema.optional(),
    filename: SafeFilenameSchema,
    mimeType: VisualEvidenceMimeSchema,
    dataBase64: Base64DataSchema,
    caption: multiLineText(1, 300).optional(),
    timestampLabel: singleLineText(1, 64).optional(),
    gridPosition: z
      .number()
      .int()
      .min(0)
      .max(MAX_EVIDENCE_PER_SESSION - 1)
      .optional(),
  })
  .strict();

export type AttachVisualEvidenceRequest = z.infer<typeof AttachVisualEvidenceRequestSchema>;

export const HumanSignOffRequestSchema = z
  .object({
    decision: z.enum(["approved", "recheck_requested"]),
    confirmedHuman: z.literal(true),
    reviewer: singleLineText(1, 120),
    expectedSha256: z.string().regex(SHA256_HEX_RE).optional(),
    note: multiLineText(1, 500).optional(),
    recheckReason: multiLineText(1, 500).optional(),
  })
  .strict()
  .superRefine((req, ctx) => {
    if (req.decision === "approved" && !req.expectedSha256) {
      ctx.addIssue({
        code: "custom",
        path: ["expectedSha256"],
        message: "expectedSha256 is required when approving a deliverable",
      });
    }
  });

export type HumanSignOffRequest = z.infer<typeof HumanSignOffRequestSchema>;

export const ListStudiosQuerySchema = z
  .object({
    category: StudioCategorySchema.optional(),
    q: z.string().max(160).optional(),
    activeOnly: z.enum(["true", "false"]).optional(),
  })
  .strict();

export type ListStudiosQuery = z.infer<typeof ListStudiosQuerySchema>;

export const ListVaultQuerySchema = z
  .object({
    category: StudioCategorySchema.optional(),
    verification: VerificationStatusSchema.optional(),
    studioId: StudioIdSchema.optional(),
    q: z.string().max(160).optional(),
  })
  .strict();

export type ListVaultQuery = z.infer<typeof ListVaultQuerySchema>;

export interface StudioListResult {
  studios: StudioChannel[];
  totalCount: number;
  activeTotalCount: number;
  countsByCategory: Record<StudioCategory, number>;
}

export interface StudioDetailResult {
  studio: StudioChannel;
  sessions: StudioSession[];
  deliverables: DeliverableArtifact[];
  evidence: VisualEvidenceItem[];
}

export interface VaultDeliverableEntry {
  deliverable: DeliverableArtifact;
  studioName: string;
  studioCategory: StudioCategory;
}
