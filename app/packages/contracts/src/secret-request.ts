import { z } from "zod";

export const SecretRequestStatus = z.enum([
  "pending",
  "saved",
  "declined",
  "cancelled",
  "timed_out",
]);
export type SecretRequestStatus = z.infer<typeof SecretRequestStatus>;

export const SecretRequestField = z.object({
  name: z.string().min(1),
  label: z.string().min(1),
  placeholder: z.string().optional(),
  secret: z.boolean(),
  optional: z.boolean(),
});
export type SecretRequestField = z.infer<typeof SecretRequestField>;

export const SecretRequestRecord = z.object({
  requestId: z.string().min(1),
  sessionId: z.string().min(1),
  projectId: z.string().nullable(),
  turnId: z.string(),
  clientRequestId: z.string().nullable(),
  label: z.string(),
  reason: z.string(),
  url: z.string().nullable(),
  placeholder: z.string().nullable(),
  delivery: z.enum(["secretRef", "file"]),
  fields: z.array(SecretRequestField).min(1).max(8),
  status: SecretRequestStatus,
  surfaceId: z.string(),
  templateId: z.literal("af.secret.request"),
  closeReason: z.string().nullable(),
  expiresAtMs: z.int(),
  createdAt: z.string(),
  updatedAt: z.string(),
  answeredAt: z.string().nullable(),
});
export type SecretRequestRecord = z.infer<typeof SecretRequestRecord>;

export const SecretRequestListResponse = z.object({
  sessionId: z.string().min(1),
  secretRequests: z.array(SecretRequestRecord),
});
export type SecretRequestListResponse = z.infer<typeof SecretRequestListResponse>;

export const SecretRequestAnswer = z.union([
  z.strictObject({ type: z.literal("save"), secret: z.string().min(1) }),
  z.strictObject({ type: z.literal("save"), values: z.record(z.string(), z.string()) }),
  z.strictObject({ type: z.literal("decline") }),
]);
export type SecretRequestAnswer = z.infer<typeof SecretRequestAnswer>;

export const AnswerSecretRequestRequest = z.strictObject({ answer: SecretRequestAnswer });
export type AnswerSecretRequestRequest = z.infer<typeof AnswerSecretRequestRequest>;

export const AnswerSecretRequestResponse = z.object({
  status: z.enum(["saved", "declined"]),
  answeredAt: z.string().min(1),
});
export type AnswerSecretRequestResponse = z.infer<typeof AnswerSecretRequestResponse>;

export const SecretRequestErrorCode = z.enum([
  "not_found",
  "already_answered",
  "agent_stopped",
  "expired",
  "fields_mismatch",
  "invalid_value",
  "owner_required",
  "forbidden",
  "store_failed",
]);
export type SecretRequestErrorCode = z.infer<typeof SecretRequestErrorCode>;

export const SessionSecretRequestUpdatedPayload = z.object({
  sessionId: z.string().min(1),
  requestId: z.string().min(1),
  status: SecretRequestStatus,
  updatedAt: z.string(),
});
export type SessionSecretRequestUpdatedPayload = z.infer<typeof SessionSecretRequestUpdatedPayload>;
