import { z } from "zod";

export const P45_CANONICAL_ACTION_CLASSES = [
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

export type P45ActionClass = (typeof P45_CANONICAL_ACTION_CLASSES)[number];

export const P45ActionClassSchema = z.enum(P45_CANONICAL_ACTION_CLASSES);

export const P45Sha256HexSchema = z.string().regex(/^[0-9a-f]{64}$/);

export const P45_EXTERNAL_EFFECT_KINDS = ["image", "video", "tts", "post"] as const;
export type P45ExternalEffectKind = (typeof P45_EXTERNAL_EFFECT_KINDS)[number];
export const P45ExternalEffectKindSchema = z.enum(P45_EXTERNAL_EFFECT_KINDS);

export const P45_EXTERNAL_EFFECT_STATES = [
  "reserved",
  "submitted",
  "committed",
  "uncertain",
  "released",
] as const;
export type P45ExternalEffectState = (typeof P45_EXTERNAL_EFFECT_STATES)[number];
export const P45ExternalEffectStateSchema = z.enum(P45_EXTERNAL_EFFECT_STATES);

export const ExternalEffectKeyInputSchema = z
  .object({
    accountId: z.string().trim().min(1).max(160),
    targetChannelOrRecipient: z.string().trim().min(1).max(256),
    approvedIntentSha256: P45Sha256HexSchema,
    artifactSha256: P45Sha256HexSchema,
  })
  .strict();

export type ExternalEffectKeyInput = z.infer<typeof ExternalEffectKeyInputSchema>;

export const ExternalEffectRecordSchema = z
  .object({
    effectId: P45Sha256HexSchema,
    botId: z.string().trim().min(1).max(128),
    runId: z.string().trim().min(1).max(128),
    slotIndex: z.number().int().min(0).max(7),
    kind: P45ExternalEffectKindSchema,
    state: P45ExternalEffectStateSchema,
    accountId: z.string().trim().min(1).max(160),
    targetChannelOrRecipient: z.string().trim().min(1).max(256),
    approvedIntentSha256: P45Sha256HexSchema,
    artifactSha256: P45Sha256HexSchema,
    estimatedCostMicros: z.number().int().min(0),
    pendingCostMicros: z.number().int().min(0),
    confirmedCostMicros: z.number().int().min(0),
    remoteJobId: z.string().trim().min(1).max(256).nullable(),
    remoteReceiptId: z.string().trim().min(1).max(256).nullable(),
    updatedAt: z.number().int().min(0),
  })
  .strict();

export type ExternalEffectRecord = z.infer<typeof ExternalEffectRecordSchema>;

export const P45_CONTENT_PLATFORMS = [
  "x",
  "threads",
  "linkedin",
  "instagram",
  "youtube",
  "blog_article",
] as const;
export type P45ContentPlatform = (typeof P45_CONTENT_PLATFORMS)[number];
export const P45ContentPlatformSchema = z.enum(P45_CONTENT_PLATFORMS);

export const P45_PLATFORM_VALIDATOR_IDS = [
  "x_thread",
  "linkedin",
  "instagram_carousel",
  "youtube_shorts",
  "blog_article",
] as const;
export type PlatformValidatorId = (typeof P45_PLATFORM_VALIDATOR_IDS)[number];
export const PlatformValidatorIdSchema = z.enum(P45_PLATFORM_VALIDATOR_IDS);

export const PLATFORM_VALIDATOR_RULES_VERSION = "2026-11-25.v1";
export const MAX_BRAND_DICTIONARY_ENTRIES = 2_000;

export const THREADS_RULE_TABLE_DATA = Object.freeze({
  platform: "threads" as const,
  maxBodyChars: 500,
  carouselMinItems: 2,
  carouselMaxItems: 20,
  maxTextAttachmentChars: 10_000,
});

export const PlatformMediaItemSchema = z
  .object({
    kind: z.enum(["image", "video", "pdf"]),
    mimeType: z.string().trim().min(1).max(96),
    widthPx: z.number().int().positive().max(16384).optional(),
    heightPx: z.number().int().positive().max(16384).optional(),
    durationSec: z.number().finite().positive().max(43_200).optional(),
    sizeBytes: z.number().int().nonnegative().optional(),
  })
  .strict();

export type PlatformMediaItem = z.infer<typeof PlatformMediaItemSchema>;

export const XContentPayloadSchema = z
  .object({
    platform: z.literal("x"),
    text: z.string(),
    media: z.array(PlatformMediaItemSchema).max(32).default([]),
  })
  .strict();

export const ThreadsContentPayloadSchema = z
  .object({
    platform: z.literal("threads"),
    text: z.string(),
    textAttachment: z.string().optional(),
    media: z.array(PlatformMediaItemSchema).max(32).default([]),
  })
  .strict();

export const LinkedInContentPayloadSchema = z
  .object({
    platform: z.literal("linkedin"),
    text: z.string(),
    media: z.array(PlatformMediaItemSchema).max(32).default([]),
  })
  .strict();

export const InstagramContentPayloadSchema = z
  .object({
    platform: z.literal("instagram"),
    caption: z.string(),
    media: z.array(PlatformMediaItemSchema).max(32).default([]),
  })
  .strict();

export const YouTubeContentPayloadSchema = z
  .object({
    platform: z.literal("youtube"),
    title: z.string(),
    description: z.string(),
    isShort: z.boolean().default(false),
    media: z.array(PlatformMediaItemSchema).max(4).default([]),
  })
  .strict();

export const BlogArticleCitationSchema = z
  .object({
    label: z.string().trim().min(1).max(200),
    url: z.string().trim().min(1).max(2048),
  })
  .strict();

export const BlogArticleContentPayloadSchema = z
  .object({
    platform: z.literal("blog_article"),
    title: z.string(),
    bodyMarkdown: z.string(),
    citations: z.array(BlogArticleCitationSchema).max(100).default([]),
    requireCitations: z.boolean().default(false),
    media: z.array(PlatformMediaItemSchema).max(32).default([]),
  })
  .strict();

export const XThreadPostSchema = z
  .object({
    text: z.string(),
    media: z.array(PlatformMediaItemSchema).max(32).default([]),
  })
  .strict();

export const XThreadPayloadSchema = z
  .object({
    platform: z.literal("x_thread"),
    posts: z.array(XThreadPostSchema).min(1).max(25),
  })
  .strict();

export type XThreadPayload = z.infer<typeof XThreadPayloadSchema>;

export const PlatformContentPayloadSchema = z.discriminatedUnion("platform", [
  XContentPayloadSchema,
  ThreadsContentPayloadSchema,
  LinkedInContentPayloadSchema,
  InstagramContentPayloadSchema,
  YouTubeContentPayloadSchema,
  BlogArticleContentPayloadSchema,
]);

export type PlatformContentPayload = z.infer<typeof PlatformContentPayloadSchema>;

export const PlatformValidationIssueSchema = z
  .object({
    code: z.string().trim().min(1).max(96),
    severity: z.enum(["error", "advisory"]),
    field: z.string().trim().min(1).max(96),
    message: z.string().trim().min(1).max(500),
  })
  .strict();

export type PlatformValidationIssue = z.infer<typeof PlatformValidationIssueSchema>;

export const PlatformValidationReportSchema = z
  .object({
    platform: z.union([P45ContentPlatformSchema, PlatformValidatorIdSchema]),
    rulesVersion: z.string().trim().min(1).max(64).default(PLATFORM_VALIDATOR_RULES_VERSION),
    valid: z.boolean(),
    issues: z.array(PlatformValidationIssueSchema),
    hook210Advisory: z.boolean().optional(),
    lengthRuleAbsent: z.boolean().optional(),
    metrics: z
      .object({
        weightedLength: z.number().int().nonnegative().optional(),
        graphemeLength: z.number().int().nonnegative().optional(),
        textAttachmentLength: z.number().int().nonnegative().optional(),
        titleLength: z.number().int().nonnegative().optional(),
        descriptionUtf8Bytes: z.number().int().nonnegative().optional(),
        hashtagCount: z.number().int().nonnegative().optional(),
        citationCount: z.number().int().nonnegative().optional(),
        postCount: z.number().int().nonnegative().optional(),
        mediaCount: z.number().int().nonnegative(),
      })
      .strict(),
  })
  .strict();

export type PlatformValidationReport = z.infer<typeof PlatformValidationReportSchema>;

export const BrandDictionarySchema = z
  .object({
    dictSha256: P45Sha256HexSchema,
    forbiddenTerms: z.array(z.string().trim().min(1).max(200)).max(MAX_BRAND_DICTIONARY_ENTRIES),
    piiAllowlistSha256: z.array(P45Sha256HexSchema).max(500).default([]),
  })
  .strict();

export type BrandDictionary = z.infer<typeof BrandDictionarySchema>;

export const BrandToneGuardReportSchema = z
  .object({
    verdict: z.enum(["pass", "fail"]),
    rulesVersion: z.string().trim().min(1).max(64),
    dictSha256: P45Sha256HexSchema.nullable(),
    reportSha256: P45Sha256HexSchema,
    findings: z.array(PlatformValidationIssueSchema),
  })
  .strict();

export type BrandToneGuardReport = z.infer<typeof BrandToneGuardReportSchema>;

export const RgbTupleSchema = z.tuple([
  z.number().int().min(0).max(255),
  z.number().int().min(0).max(255),
  z.number().int().min(0).max(255),
]);

export const SlideCardSpecSchema = z
  .object({
    heading: z.string().trim().min(1).max(160),
    body: z.string().trim().min(1).max(1200),
    footer: z.string().trim().min(1).max(120).optional(),
    backgroundRgb: RgbTupleSchema.optional(),
    accentRgb: RgbTupleSchema.optional(),
  })
  .strict();

export const SlideDeckSpecSchema = z
  .object({
    title: z.string().trim().min(1).max(160),
    widthPx: z.number().int().min(64).max(2048).default(640),
    heightPx: z.number().int().min(64).max(2048).default(800),
    slides: z.array(SlideCardSpecSchema).min(1).max(20),
  })
  .strict();

export type SlideCardSpec = z.infer<typeof SlideCardSpecSchema>;
export type SlideDeckSpec = z.infer<typeof SlideDeckSpecSchema>;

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
  "calendar_ics",
] as const;

export type P45DeliverableType = (typeof P45_DELIVERABLE_TYPES)[number];

export interface P45ArtifactVaultBlob {
  readonly vaultRef: string;
  readonly bytes: Uint8Array;
  readonly sha256: string;
}

export interface P45ArtifactVault {
  get(vaultRef: string): P45ArtifactVaultBlob | null;
}

export interface P45ValidatorFinding {
  readonly code: string;
  readonly message: string;
  readonly path?: string;
}

export interface P45ValidatorResult {
  readonly validatorId: string;
  readonly version: string;
  readonly pass: boolean;
  readonly findings: readonly P45ValidatorFinding[];
  readonly metadata?: Readonly<Record<string, unknown>>;
}

export interface P45ValidatableArtifact {
  readonly type: P45DeliverableType;
  readonly artifactSha256: string;
  readonly vaultRef: string;
  readonly bytes: Uint8Array;
  readonly expectedStepId?: string | null;
  readonly vault?: P45ArtifactVault;
  readonly spec?: Readonly<Record<string, unknown>>;
}

export interface P45DeliverableValidator {
  readonly id: string;
  readonly version: string;
  readonly deliverableType: P45DeliverableType;
  validate(artifact: P45ValidatableArtifact): P45ValidatorResult;
}

export const ConnectorDraftGrantSchema = z
  .object({
    grantId: z.string().trim().min(1).max(128),
    botId: z.string().trim().min(1).max(128),
    connectorId: z.string().trim().min(1).max(128),
    accountId: z.string().trim().min(1).max(160),
    kind: z.enum(["email", "calendar"]),
    allowedActionClasses: z.array(P45ActionClassSchema).min(1).max(12),
  })
  .strict();

export type ConnectorDraftGrant = z.infer<typeof ConnectorDraftGrantSchema>;

export const SeenThreadRecordSchema = z
  .object({
    botId: z.string().trim().min(1).max(128),
    runId: z.string().trim().min(1).max(128),
    accountId: z.string().trim().min(1).max(160),
    threadId: z.string().trim().min(1).max(256),
    originalSenders: z.array(z.string().trim().min(3).max(256)).min(1).max(64),
    observedAt: z.number().int().min(0),
  })
  .strict();

export type SeenThreadRecord = z.infer<typeof SeenThreadRecordSchema>;

export const EmailAttachmentDescriptorSchema = z
  .object({
    filename: z.string().trim().min(1).max(255),
    mimeType: z.string().trim().min(1).max(128),
    sizeBytes: z.number().int().min(0),
    sha256: P45Sha256HexSchema,
  })
  .strict();

export const EmailDraftRequestSchema = z
  .object({
    botId: z.string().trim().min(1).max(128),
    runId: z.string().trim().min(1).max(128),
    accountId: z.string().trim().min(1).max(160),
    threadId: z.string().trim().min(1).max(256),
    to: z.array(z.string().trim().min(3).max(256)).min(1).max(32),
    cc: z.array(z.string().trim().min(3).max(256)).max(32).default([]),
    subject: z.string().trim().min(1).max(256),
    bodyText: z.string().min(1).max(65_536),
    attachments: z.array(EmailAttachmentDescriptorSchema).max(32).default([]),
  })
  .strict();

export type EmailDraftRequest = z.infer<typeof EmailDraftRequestSchema>;

export const CalendarDraftRequestSchema = z
  .object({
    botId: z.string().trim().min(1).max(128),
    runId: z.string().trim().min(1).max(128),
    accountId: z.string().trim().min(1).max(160),
    uid: z.string().trim().min(1).max(256),
    summary: z.string().trim().min(1).max(256),
    dtStart: z
      .string()
      .trim()
      .regex(/^\d{8}T\d{6}Z?$/),
    dtEnd: z
      .string()
      .trim()
      .regex(/^\d{8}T\d{6}Z?$/),
    tzid: z
      .string()
      .trim()
      .min(1)
      .max(96)
      .regex(/^[A-Za-z0-9_+-]+(?:\/[A-Za-z0-9_+-]+)*$/),
    dtStampUtc: z
      .string()
      .trim()
      .regex(/^\d{8}T\d{6}Z$/)
      .optional(),
    description: z.string().max(16_384).optional(),
    attendees: z.array(z.string().trim().min(1).max(256)).max(64).default([]),
  })
  .strict();

export type CalendarDraftRequest = z.infer<typeof CalendarDraftRequestSchema>;

export const DraftFenceDecisionSchema = z
  .object({
    decision: z.enum(["allow", "deny"]),
    actionClass: P45ActionClassSchema,
    code: z.string().trim().min(1).max(96),
    draftId: z.string().trim().min(1).max(128).optional(),
    deduplicated: z.boolean().optional(),
    icsContent: z.string().optional(),
    message: z.string().trim().min(1).max(500),
  })
  .strict();

export type DraftFenceDecision = z.infer<typeof DraftFenceDecisionSchema>;
