import { z } from "zod";

export const PAGE_COMPILER_VERSION = "p45-page-compiler/1" as const;
export const MAX_PAGE_DATA_SNAPSHOT_BYTES = 1_048_576;
export const MAX_PAGE_SOURCE_BYTES = 524_288;
export const PREVIEW_BLOB_LRU_MAX_ENTRIES = 12;
export const PREVIEW_BLOB_LRU_MAX_BYTES = 64 * 1024 * 1024;
export const CAROUSEL_WINDOW_SIZE = 5;
export const MAX_RENDERED_LIBRARY_ROWS = 50;

export const SHA256_HEX_RE = /^[a-f0-9]{64}$/;
export const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;

export const Sha256HexSchema = z.string().regex(SHA256_HEX_RE);
export const SafeEntityIdSchema = z.string().regex(SAFE_ID_RE);

export const P45ActionClassSchema = z.enum([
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
]);
export type P45ActionClass = z.infer<typeof P45ActionClassSchema>;

export const PageSourceKindSchema = z.enum(["html_subset", "page_blocks_v1"]);
export type PageSourceKind = z.infer<typeof PageSourceKindSchema>;

export const PageVisibilitySchema = z.enum(["private", "link", "people"]);
export type PageVisibility = z.infer<typeof PageVisibilitySchema>;

export const KpiItemSchema = z.object({
  id: SafeEntityIdSchema,
  label: z.string().min(1).max(120),
  value: z.union([z.number().finite(), z.string().min(1).max(120)]),
  unit: z.string().max(32).optional(),
  aggregateColumn: z.string().min(1).max(80).optional(),
  aggregateOp: z.enum(["sum", "count", "avg", "min", "max"]).optional(),
});
export type KpiItem = z.infer<typeof KpiItemSchema>;

export const KpiGridBlockSchema = z.object({
  kind: z.literal("KpiGrid"),
  title: z.string().min(1).max(160).optional(),
  items: z.array(KpiItemSchema).min(1).max(16),
});

export const DataTableColumnSchema = z.object({
  key: z.string().min(1).max(80),
  label: z.string().min(1).max(120),
  dataType: z.enum(["string", "number", "date"]),
  filterable: z.boolean().default(true),
  sortable: z.boolean().default(true),
});
export type DataTableColumn = z.infer<typeof DataTableColumnSchema>;

export const DataTableBlockSchema = z.object({
  kind: z.literal("DataTable"),
  title: z.string().min(1).max(160).optional(),
  columns: z.array(DataTableColumnSchema).min(1).max(24),
  maxPreviewRows: z.number().int().min(1).max(200).default(50),
});

export const SvgChartPointSchema = z.object({
  label: z.string().min(1).max(64),
  value: z.number().finite(),
});

export const SvgChartBlockSchema = z.object({
  kind: z.literal("SvgChart"),
  title: z.string().min(1).max(160),
  chartType: z.enum(["bar", "line", "sparkline"]),
  points: z.array(SvgChartPointSchema).min(1).max(60),
  width: z.number().int().min(120).max(960).default(480),
  height: z.number().int().min(60).max(480).default(180),
});

export const CalloutBlockSchema = z.object({
  kind: z.literal("Callout"),
  tone: z.enum(["info", "warn", "danger", "success"]),
  title: z.string().min(1).max(160),
  body: z.string().min(1).max(4000),
});

export const TabsCssOnlyBlockSchema = z.object({
  kind: z.literal("TabsCssOnly"),
  tabs: z
    .array(
      z.object({
        id: SafeEntityIdSchema,
        label: z.string().min(1).max(80),
        body: z.string().min(1).max(4000),
      }),
    )
    .min(1)
    .max(8),
});

export const SlideDeckCardSchema = z.object({
  id: SafeEntityIdSchema,
  heading: z.string().min(1).max(160),
  body: z.string().min(1).max(2000),
  caption: z.string().max(240).optional(),
  assetId: SafeEntityIdSchema.optional(),
});

export const SlideDeckBlockSchema = z.object({
  kind: z.literal("SlideDeck"),
  title: z.string().min(1).max(160).optional(),
  aspectRatio: z.enum(["1/1", "4/5", "9/16", "16/9"]).default("16/9"),
  slides: z.array(SlideDeckCardSchema).min(1).max(20),
});

export const PageBlockSchema = z.discriminatedUnion("kind", [
  KpiGridBlockSchema,
  DataTableBlockSchema,
  SvgChartBlockSchema,
  CalloutBlockSchema,
  TabsCssOnlyBlockSchema,
  SlideDeckBlockSchema,
]);
export type PageBlock = z.infer<typeof PageBlockSchema>;

export const PageBlockSpecV1Schema = z.object({
  schemaVersion: z.literal("page_blocks_v1"),
  title: z.string().min(1).max(200),
  subtitle: z.string().max(400).optional(),
  blocks: z.array(PageBlockSchema).min(1).max(32),
});
export type PageBlockSpecV1 = z.infer<typeof PageBlockSpecV1Schema>;

export const DataSnapshotRowSchema = z.record(
  z.string().min(1).max(80),
  z.union([z.string().max(1000), z.number().finite(), z.boolean(), z.null()]),
);
export type DataSnapshotRow = z.infer<typeof DataSnapshotRowSchema>;

export const PageDataSnapshotSchema = z.object({
  dateColumn: z.string().min(1).max(80).optional(),
  columns: z.array(DataTableColumnSchema).max(24).default([]),
  rows: z.array(DataSnapshotRowSchema).max(5000).default([]),
  declaredKpis: z
    .array(
      z.object({
        id: SafeEntityIdSchema,
        label: z.string().min(1).max(120),
        column: z.string().min(1).max(80),
        op: z.enum(["sum", "count", "avg", "min", "max"]),
        expectedValue: z.number().finite(),
        tolerance: z.number().nonnegative().default(0.01),
      }),
    )
    .max(16)
    .default([]),
});
export type PageDataSnapshot = z.infer<typeof PageDataSnapshotSchema>;

export const PageAssetRefSchema = z.object({
  assetId: SafeEntityIdSchema,
  mimeType: z.enum(["image/png", "image/jpeg", "image/webp", "image/svg+xml"]),
  sha256: Sha256HexSchema,
  byteLength: z
    .number()
    .int()
    .min(1)
    .max(16 * 1024 * 1024),
  dataUri: z
    .string()
    .max(4 * 1024 * 1024)
    .optional(),
});
export type PageAssetRef = z.infer<typeof PageAssetRefSchema>;

export const PageCompileInputSchema = z.object({
  pageId: SafeEntityIdSchema,
  botId: SafeEntityIdSchema,
  version: z.number().int().min(1),
  title: z.string().min(1).max(200),
  sourceKind: PageSourceKindSchema,
  htmlSource: z.string().max(MAX_PAGE_SOURCE_BYTES).optional(),
  blocksSpec: PageBlockSpecV1Schema.optional(),
  dataSnapshot: PageDataSnapshotSchema.optional(),
  assets: z.array(PageAssetRefSchema).max(32).default([]),
});
export type PageCompileInput = z.infer<typeof PageCompileInputSchema>;

export const InertLinkRecordSchema = z.object({
  originalHref: z.string().max(2048),
  label: z.string().max(500),
});
export type InertLinkRecord = z.infer<typeof InertLinkRecordSchema>;

export const CompiledPageBundleSchema = z.object({
  pageId: SafeEntityIdSchema,
  botId: SafeEntityIdSchema,
  version: z.number().int().min(1),
  compilerVersion: z.literal(PAGE_COMPILER_VERSION),
  sourceKind: PageSourceKindSchema,
  title: z.string().min(1).max(200),
  html: z.string(),
  css: z.string(),
  cspHeader: z.string().min(1),
  sandboxAttr: z.literal(""),
  sourceSha256: Sha256HexSchema,
  dataSnapshotSha256: Sha256HexSchema,
  compiledSha256: Sha256HexSchema,
  assetsSha256: Sha256HexSchema,
  styleSha256: z.string().min(1),
  inertLinks: z.array(InertLinkRecordSchema),
  dataSnapshot: PageDataSnapshotSchema,
  assets: z.array(PageAssetRefSchema),
});
export type CompiledPageBundle = z.infer<typeof CompiledPageBundleSchema>;

export const PageShareApprovalInputSchema = z.object({
  pageId: SafeEntityIdSchema,
  version: z.number().int().min(1),
  baseVersion: z.number().int().min(0),
  sourceSha256: Sha256HexSchema,
  dataSnapshotSha256: Sha256HexSchema,
  compiledSha256: Sha256HexSchema,
  assetsSha256: Sha256HexSchema,
  styleSha256: z.string().min(1),
  compilerVersion: z.string().min(1),
  visibility: PageVisibilitySchema,
  allowedReaders: z.array(SafeEntityIdSchema).max(256),
});
export type PageShareApprovalInput = z.infer<typeof PageShareApprovalInputSchema>;

export function canonicalizeAllowedReaders(readers: readonly string[]): string[] {
  const unique = new Set<string>();
  for (const r of readers) {
    const trimmed = r.trim();
    if (trimmed.length > 0) unique.add(trimmed);
  }
  return Array.from(unique).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

export function buildShareApprovalTuple(input: PageShareApprovalInput): readonly unknown[] {
  return [
    input.pageId,
    input.version,
    input.baseVersion,
    input.sourceSha256,
    input.dataSnapshotSha256,
    input.compiledSha256,
    input.assetsSha256,
    input.styleSha256,
    input.compilerVersion,
    input.visibility,
    canonicalizeAllowedReaders(input.allowedReaders),
  ] as const;
}

export const PageLineDiffHunkSchema = z.object({
  lineNumber: z.number().int().min(1),
  kind: z.enum(["added", "removed", "context"]),
  text: z.string(),
});
export type PageLineDiffHunk = z.infer<typeof PageLineDiffHunkSchema>;

export const PageRecordSchema = z.object({
  pageId: SafeEntityIdSchema,
  botId: SafeEntityIdSchema,
  ownerId: SafeEntityIdSchema,
  title: z.string().min(1).max(200),
  sourceKind: PageSourceKindSchema,
  currentVersion: z.number().int().min(1),
  approvedVersion: z.number().int().min(1).nullable(),
  visibility: PageVisibilitySchema,
  allowedReaders: z.array(SafeEntityIdSchema),
  shareApprovalId: SafeEntityIdSchema.nullable(),
  shareApprovalDigest: Sha256HexSchema.nullable(),
  bundlePath: z.string().min(1),
  compiledSha256: Sha256HexSchema,
  sourceSha256: Sha256HexSchema,
  dataSnapshotSha256: Sha256HexSchema,
  assetsSha256: Sha256HexSchema,
  styleSha256: z.string().min(1),
  compilerVersion: z.string().min(1),
  expiresAt: z.number().int().nullable(),
  revokedAt: z.number().int().nullable(),
  createdAt: z.number().int(),
  updatedAt: z.number().int(),
});
export type PageRecord = z.infer<typeof PageRecordSchema>;

export const LibraryCategorySchema = z.enum(["pages", "files", "apps"]);
export type LibraryCategory = z.infer<typeof LibraryCategorySchema>;

export const LibraryIntegrityStatusSchema = z.enum(["SEALED", "DRAFT", "TAMPERED"]);
export type LibraryIntegrityStatus = z.infer<typeof LibraryIntegrityStatusSchema>;

export const BotLibraryEntrySchema = z.object({
  id: SafeEntityIdSchema,
  botId: SafeEntityIdSchema,
  category: LibraryCategorySchema,
  subtype: z.enum(["bot_page", "deliverable", "workflow", "playbook"]),
  title: z.string().min(1).max(200),
  integrity: LibraryIntegrityStatusSchema,
  expectedSha256: Sha256HexSchema.nullable(),
  observedSha256: Sha256HexSchema.nullable(),
  visibility: PageVisibilitySchema.optional(),
  version: z.number().int().min(1).optional(),
  byteLength: z.number().int().nonnegative().optional(),
  updatedAt: z.number().int(),
  tamperReason: z.string().max(240).optional(),
});
export type BotLibraryEntry = z.infer<typeof BotLibraryEntrySchema>;

export const PackInstallPreviewSchema = z.object({
  intentId: SafeEntityIdSchema,
  packName: z.string().min(1).max(160),
  sourceFormat: z.enum([
    "native_recipe_v2",
    "botmrr_markdown",
    "grok_bot_prompt_json_v1",
    "agent_skill_dir",
    "agent_plugin_manifest",
  ]),
  bundleSha256: Sha256HexSchema,
  previewSha256: Sha256HexSchema,
  targetAutonomyLevel: z.literal(0),
  routinesPaused: z.literal(true),
  scriptsInert: z.literal(true),
  enabledCapabilities: z.tuple([]),
  skillsCount: z.number().int().nonnegative().max(256),
  blockers: z.array(z.string().min(1).max(240)),
  lossReport: z.object({
    droppedFields: z.array(z.string().max(120)),
    droppedMultiAgentTopology: z.boolean(),
    warnings: z.array(z.string().max(240)),
  }),
});
export type PackInstallPreview = z.infer<typeof PackInstallPreviewSchema>;
