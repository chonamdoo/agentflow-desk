import { z } from "zod";
import { Id } from "../common";

const resumeToken = z
  .string()
  .min(1)
  .refine((value) => value.trim() === value);

export const RoomDeliveryQuery = z.strictObject({
  roomSendScope: z.string().regex(/^[a-f0-9]{64}$/),
  clientMessageId: z.string().regex(/^[a-f0-9]{32}$/),
});

export const RoomExecutionHold = z.strictObject({
  reason: z.literal("sender_corrected"),
  clientMessageId: RoomDeliveryQuery.shape.clientMessageId,
});
export type RoomExecutionHold = z.infer<typeof RoomExecutionHold>;

export const RoomDeliveryResume = RoomDeliveryQuery.extend({ resumeToken });

export const RoomDeliveryResult = z.discriminatedUnion("status", [
  z.strictObject({ status: z.enum(["accepted", "reserved", "unknown"]) }),
  z.strictObject({ status: z.literal("resumable"), resumeToken }),
]);

export type RoomDeliveryResult = z.infer<typeof RoomDeliveryResult>;

const evidenceId = Id.refine((id) => id === id.trim() && id !== "." && id !== "..");

export const RoomReplyProgress = z
  .strictObject({
    chainId: evidenceId,
    complete: z.boolean(),
    settled: z.boolean().optional(),
    result: z.enum(["complete", "pending", "partial", "unavailable"]).optional(),
    answeredCount: z.number().int().nonnegative().optional(),
    skippedCount: z.number().int().nonnegative().optional(),
    pairs: z
      .array(
        z.strictObject({
          originMessageId: evidenceId,
          recipientId: evidenceId,
          outcome: z.string().min(1).optional(),
          executed: z.boolean(),
          handedOff: z.boolean(),
          replyMessageId: evidenceId.nullable(),
          retryAfter: z.string().min(1).nullable().optional(),
          resolvedAt: z.number().int().nonnegative().nullable().optional(),
        }),
      )
      .min(1),
  })
  .refine(({ complete, pairs }) => {
    const seen = new Set<string>();
    const replies = new Set<string>();
    for (const pair of pairs) {
      const key = JSON.stringify([pair.originMessageId, pair.recipientId]);
      if (seen.has(key)) return false;
      seen.add(key);
      if (pair.replyMessageId === null) {
        if (complete) return false;
      } else {
        if (
          !pair.executed ||
          replies.has(pair.replyMessageId) ||
          pair.replyMessageId === pair.originMessageId
        )
          return false;
        replies.add(pair.replyMessageId);
      }
    }
    return true;
  });
export type RoomReplyProgress = z.infer<typeof RoomReplyProgress>;

export const RoomReplyProgressResult = z.strictObject({
  chainId: evidenceId,
  replyProgress: RoomReplyProgress.optional(),
});
