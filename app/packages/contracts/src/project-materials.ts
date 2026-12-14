import { z } from "zod";

export const ProjectMaterialKind = z.enum(["document", "notes", "code", "data", "other"]);
export type ProjectMaterialKind = z.infer<typeof ProjectMaterialKind>;

export const ProjectMaterialSha256 = z.string().regex(/^[0-9a-f]{64}$/);
export type ProjectMaterialSha256 = z.infer<typeof ProjectMaterialSha256>;

export const ProjectMaterialItem = z.object({
  materialId: z.string().min(1),
  projectId: z.string().min(1),
  relPath: z.string().min(1),
  title: z.string(),
  kind: ProjectMaterialKind,
  sizeBytes: z.int().nonnegative(),
  mtime: z.string().min(1),
  sha256: ProjectMaterialSha256,
  excerpt: z.string(),
  truncated: z.boolean(),
});
export type ProjectMaterialItem = z.infer<typeof ProjectMaterialItem>;

export const ProjectMaterialsListResponse = z.object({
  projectId: z.string().min(1).optional(),
  items: z.array(ProjectMaterialItem),
});
export type ProjectMaterialsListResponse = z.infer<typeof ProjectMaterialsListResponse>;

export const ProjectMaterialPreviewResponse = ProjectMaterialItem.extend({
  content: z.string().nullable(),
  previewAvailable: z.boolean().optional(),
}).transform((raw) => ({
  ...raw,
  previewAvailable: raw.previewAvailable ?? raw.content !== null,
}));
export type ProjectMaterialPreviewResponse = z.infer<typeof ProjectMaterialPreviewResponse>;

export const MaterialRef = z.object({
  id: z.string().min(1),
  projectId: z.string().min(1),
  sha256: ProjectMaterialSha256,
  kind: ProjectMaterialKind,
});
export type MaterialRef = z.infer<typeof MaterialRef>;

export const MaterialRefErrorCode = z.enum([
  "material_permission_denied",
  "project_forbidden",
  "readonly_forbidden",
  "material_unavailable",
  "material_version_mismatch",
  "material_recipient_mismatch",
  "material_request_mismatch",
]);
export type MaterialRefErrorCode = z.infer<typeof MaterialRefErrorCode>;

export const CHECKLIST_ID_PATTERN = /^[A-Za-z0-9._:-]{1,128}$/;

export const BotResultChecklistItem = z.object({
  itemId: z.string().regex(CHECKLIST_ID_PATTERN),
  checked: z.boolean(),
  updatedAt: z.string().min(1),
});
export type BotResultChecklistItem = z.infer<typeof BotResultChecklistItem>;

export const BotResultChecklistResponse = z.object({
  botId: z.string().min(1),
  blockId: z.string().regex(CHECKLIST_ID_PATTERN),
  conversationId: z.string().min(1).nullable(),
  items: z.array(BotResultChecklistItem),
  isRunDoneTruth: z.literal(false),
  createsApproval: z.literal(false),
});
export type BotResultChecklistResponse = z.infer<typeof BotResultChecklistResponse>;

export const PatchBotResultChecklistItemRequest = z
  .object({
    checked: z.boolean(),
    conversationId: z.string().min(1).optional(),
  })
  .strict();
export type PatchBotResultChecklistItemRequest = z.infer<typeof PatchBotResultChecklistItemRequest>;

export const BotResultChecklistErrorCode = z.enum([
  "invalid_checklist_input",
  "checklist_conversation_mismatch",
  "checklist_approval_block_conflict",
  "readonly_forbidden",
  "project_forbidden",
  "forbidden",
]);
export type BotResultChecklistErrorCode = z.infer<typeof BotResultChecklistErrorCode>;
