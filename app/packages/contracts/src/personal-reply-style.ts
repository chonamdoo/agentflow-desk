import { z } from "zod";

const id = z.string().regex(/^[A-Za-z0-9_.:-]{1,128}$/);
export const PersonalStyleDeviceId = id.refine((value) => value !== "." && value !== "..");
export const PersonalStyleAccess = z.strictObject({ allowed: z.boolean() });
export const PersonalAssistContext = z.strictObject({ accountId: id, deviceId: id });
export type PersonalAssistContext = z.infer<typeof PersonalAssistContext>;
export const PERSONAL_STYLE_LIMIT = 10;
export const PERSONAL_TEXT_LIMIT = 1000;
export const PersonalStyleText = z
  .string()
  .refine((value) => {
    const length = Array.from(value.trim()).length;
    if (!length || length > PERSONAL_TEXT_LIMIT) return false;
    for (const char of value) {
      const code = char.charCodeAt(0);
      if ((code < 32 && ![9, 10, 13].includes(code)) || (code >= 127 && code <= 159)) return false;
    }
    return true;
  })
  .transform((value) => value.trim());
const example = z.strictObject({
  accountId: id,
  exampleId: id.refine((value) => value !== "." && value !== ".."),
  text: PersonalStyleText,
  createdAtMs: z.int().nonnegative(),
});

export const PersonalReplyStyle = z
  .strictObject({
    accountId: id,
    styleActive: z.boolean(),
    examples: z.array(example).max(PERSONAL_STYLE_LIMIT),
  })
  .refine(
    ({ accountId, examples, styleActive }) =>
      examples.every((item) => item.accountId === accountId) &&
      new Set(examples.map((item) => item.exampleId)).size === examples.length &&
      styleActive === examples.length > 0,
  );
export type PersonalReplyStyle = z.infer<typeof PersonalReplyStyle>;
export const PersonalStyleAdded = z.strictObject({ example });
export const PersonalStyleRemoved = z.strictObject({ deleted: z.literal(true) });
export const PersonalStyleRevoked = z.strictObject({
  revoked: z.literal(true),
  deletedCount: z.int().nonnegative(),
});
const draftBody = z.string().refine((value) => value.trim().length > 0);
export const PersonalDraft = z.strictObject({
  requestId: id.refine((value) => value !== "." && value !== ".."),
  draft: draftBody,
});
export type PersonalDraft = z.infer<typeof PersonalDraft>;
export const PersonalStyledDraft = z.strictObject({
  requestId: PersonalDraft.shape.requestId,
  styledDraft: draftBody,
});
export const PersonalDraftStyleErrorCode = z.enum([
  "invalid_request",
  "invalid_request_id",
  "draft_not_found",
  "draft_expired",
  "draft_pending",
  "draft_request_conflict",
  "draft_cancelled",
  "draft_failed",
  "draft_store_failed",
  "style_unavailable",
  "style_pending",
  "style_changed",
  "style_failed",
  "style_facts_unverified",
]);
export type PersonalDraftStyleErrorCode = z.infer<typeof PersonalDraftStyleErrorCode>;
export const PersonalDraftStyleError = z.object({
  error: z.object({ code: PersonalDraftStyleErrorCode }),
});
