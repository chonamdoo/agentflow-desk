import { z } from "zod";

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
