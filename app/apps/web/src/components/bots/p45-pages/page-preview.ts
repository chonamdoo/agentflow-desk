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

const stored = z.strictObject({
  pageId: SafeEntityIdSchema,
  title: PageRecordSchema.shape.title,
  sourceKind: PageSourceKindSchema,
  cspHeader: z.literal("default-src 'none'; sandbox"),
  blocks: z.array(PageBlockSchema).max(32),
  content: z.string().max(MAX_PAGE_SOURCE_BYTES).nullable(),
  dataSnapshot: PageDataSnapshotSchema.optional(),
});
const envelope = z.object({ page: PageRecordSchema, bundle: z.unknown() });

export function readPagePreview(
  value: unknown,
  botId: string,
  pageId: string,
  serverTime: number,
  requestedAt: { monotonic: number; wall: number },
) {
  const parsed = envelope.safeParse(value);
  if (!parsed.success) return null;
  const { page, bundle } = parsed.data;
  if (
    page.botId !== botId ||
    page.pageId !== pageId ||
    page.revokedAt !== null ||
    (page.expiresAt !== null && (!Number.isFinite(serverTime) || page.expiresAt <= serverTime))
  )
    return null;
  const displayDeadline =
    page.expiresAt === null
      ? null
      : {
          ...requestedAt,
          lifetime: page.expiresAt - serverTime - 999,
        };
  const decoded =
    page.compilerVersion === "v1"
      ? stored.safeParse(bundle)
      : CompiledPageBundleSchema.safeParse(bundle);
  if (!decoded.success) return null;
  const body = decoded.data;
  if (body.pageId !== pageId || body.sourceKind !== page.sourceKind || body.title !== page.title)
    return null;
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
    )
      return null;
    return { ...body, displayDeadline };
  }
  if (body.sourceKind === "html_subset" && body.blocks.length) return null;
  return {
    ...body,
    botId,
    version: page.currentVersion,
    displayDeadline,
    assets: [],
    dataSnapshot: body.dataSnapshot ?? { columns: [], rows: [], declaredKpis: [] },
  };
}

export type PagePreview = NonNullable<ReturnType<typeof readPagePreview>>;
