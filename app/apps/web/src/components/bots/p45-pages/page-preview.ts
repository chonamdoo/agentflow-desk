import {
  CompiledPageBundleSchema,
  MAX_PAGE_SOURCE_BYTES,
  PageBlockSchema,
  PageDataSnapshotSchema,
  PageRecordSchema,
  PageSourceKindSchema,
  SafeEntityIdSchema,
} from "@codeden/contracts/bots";
import { z } from "zod";

export const HTTP_DATE_PRECISION_MS = 999;
export const MAX_EXPIRY_RECHECK_MS = 15_000;

export interface ExpiryDeadline {
  readonly monotonic: number;
  readonly wall: number;
  readonly lifetime: number;
}

export interface PreviewClockSample {
  readonly monotonic: number;
  readonly wall: number;
}

export function remainingPreviewMs(
  deadline: ExpiryDeadline,
  now: PreviewClockSample = { monotonic: performance.now(), wall: Date.now() },
): number {
  const monotonicElapsed = Math.max(0, now.monotonic - deadline.monotonic);
  const wallElapsed = Math.max(0, now.wall - deadline.wall);
  return deadline.lifetime - Math.max(monotonicElapsed, wallElapsed);
}

const storedPageSchema = z.strictObject({
  pageId: SafeEntityIdSchema,
  title: PageRecordSchema.shape.title,
  sourceKind: PageSourceKindSchema,
  cspHeader: z.literal("default-src 'none'; sandbox"),
  blocks: z.array(PageBlockSchema).max(32),
  content: z.string().max(MAX_PAGE_SOURCE_BYTES).nullable(),
  dataSnapshot: PageDataSnapshotSchema.optional(),
});

const htmlPreviewNodeSchema = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("heading"),
    level: z.number().int().min(1).max(6),
    text: z.string(),
  }),
  z.strictObject({
    kind: z.literal("paragraph"),
    text: z.string(),
  }),
  z.strictObject({
    kind: z.literal("quote"),
    text: z.string(),
  }),
  z.strictObject({
    kind: z.literal("code"),
    text: z.string(),
  }),
  z.strictObject({
    kind: z.literal("list"),
    ordered: z.boolean(),
    items: z.array(z.string()),
  }),
  z.strictObject({
    kind: z.literal("table"),
    caption: z.string().optional(),
    headers: z.array(z.string()),
    rows: z.array(z.array(z.string())),
  }),
  z.strictObject({
    kind: z.literal("divider"),
  }),
]);

export const HtmlResultPreviewSchema = z.strictObject({
  schema: z.literal("afdesk.html-preview/1"),
  supported: z.boolean(),
  nodes: z.array(htmlPreviewNodeSchema),
  strippedCount: z.number().int().nonnegative(),
  truncated: z.boolean().default(false),
  unsupportedReason: z.string().optional(),
});

export type HtmlPreviewNode = z.infer<typeof htmlPreviewNodeSchema>;
export type HtmlResultPreview = z.infer<typeof HtmlResultPreviewSchema>;

const envelopeSchema = z.object({
  page: PageRecordSchema,
  bundle: z.unknown(),
  htmlPreview: z.unknown().optional(),
});

export function readPagePreview(
  value: unknown,
  botId: string,
  pageId: string,
  serverTime: number,
  requestedAt: PreviewClockSample,
) {
  const parsed = envelopeSchema.safeParse(value);
  if (!parsed.success) return null;
  const { page, bundle, htmlPreview: rawHtmlPreview } = parsed.data;
  const parsedHtmlPreview =
    rawHtmlPreview !== undefined && rawHtmlPreview !== null
      ? HtmlResultPreviewSchema.safeParse(rawHtmlPreview)
      : null;
  const htmlPreview = parsedHtmlPreview?.success ? parsedHtmlPreview.data : null;
  if (page.botId !== botId || page.pageId !== pageId || page.revokedAt !== null) {
    return null;
  }
  let displayDeadline: ExpiryDeadline | null = null;
  if (page.expiresAt !== null) {
    if (!Number.isFinite(serverTime)) return null;
    const lifetime = page.expiresAt - serverTime - HTTP_DATE_PRECISION_MS;
    if (lifetime <= 0) return null;
    displayDeadline = {
      monotonic: requestedAt.monotonic,
      wall: requestedAt.wall,
      lifetime,
    };
  }
  const decoded =
    page.compilerVersion === "v1"
      ? storedPageSchema.safeParse(bundle)
      : CompiledPageBundleSchema.safeParse(bundle);
  if (!decoded.success) return null;
  const body = decoded.data;
  if (body.pageId !== pageId || body.sourceKind !== page.sourceKind || body.title !== page.title) {
    return null;
  }
  if ("compilerVersion" in body) {
    if (
      body.botId !== botId ||
      body.version !== page.currentVersion ||
      body.compilerVersion !== page.compilerVersion ||
      body.compiledSha256 !== page.compiledSha256 ||
      body.sourceSha256 !== page.sourceSha256 ||
      body.dataSnapshotSha256 !== page.dataSnapshotSha256 ||
      body.styleSha256 !== page.styleSha256 ||
      body.assetsSha256 !== page.assetsSha256
    ) {
      return null;
    }
    return { ...body, displayDeadline, htmlPreview };
  }
  if (body.sourceKind === "html_subset" && body.blocks.length > 0) return null;
  return {
    ...body,
    botId,
    version: page.currentVersion,
    displayDeadline,
    htmlPreview,
    assets: [],
    dataSnapshot: body.dataSnapshot ?? { columns: [], rows: [], declaredKpis: [] },
  };
}

export type PagePreview = NonNullable<ReturnType<typeof readPagePreview>>;
