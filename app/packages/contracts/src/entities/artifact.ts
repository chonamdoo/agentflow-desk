import { z } from "zod";
import { Id, Timestamp } from "../common";

export const ArtifactKind = z.enum(["image", "screenshot", "file", "tool_output", "evidence"]);
export type ArtifactKind = z.infer<typeof ArtifactKind>;

/** A stored file (screenshot, generated image, shared file, full tool output) under `artifacts/`. */
export const Artifact = z.object({
  id: Id,
  kind: ArtifactKind,
  name: z.string(),
  mediaType: z.string(),
  /** Path relative to `<home>/artifacts/`. */
  path: z.string(),
  sizeBytes: z.int().nonnegative(),
  sha256: z
    .string()
    .regex(/^[a-f0-9]{64}$/)
    .nullable(),
  projectId: Id.nullable(),
  sessionId: Id.nullable(),
  threadId: Id.nullable(),
  itemId: Id.nullable(),
  createdAt: Timestamp,
  isExecutable: z.boolean().optional(),
});
export type Artifact = z.infer<typeof Artifact>;

export const HtmlPreviewNodeSchema = z.discriminatedUnion("kind", [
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
  nodes: z.array(HtmlPreviewNodeSchema),
  strippedCount: z.number().int().nonnegative(),
  truncated: z.boolean().default(false),
  unsupportedReason: z.string().optional(),
});

export type HtmlPreviewNode = z.infer<typeof HtmlPreviewNodeSchema>;
export type HtmlResultPreview = z.infer<typeof HtmlResultPreviewSchema>;

export const ArtifactHtmlPreviewSchema = z.strictObject({
  artifactId: Id,
  sessionId: Id,
  itemId: Id,
  title: z.string(),
  rawSource: z.string(),
  htmlPreview: HtmlResultPreviewSchema,
});

export type ArtifactHtmlPreview = z.infer<typeof ArtifactHtmlPreviewSchema>;
