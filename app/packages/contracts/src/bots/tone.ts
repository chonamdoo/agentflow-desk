import { z } from "zod";

export const BotToneFileSchema = z.object({
  fileName: z.string().min(1),
  content: z.string(),
  sha256: z.string().min(1),
  bytes: z.number().int().nonnegative(),
  updatedAt: z.number(),
});
export type BotToneFile = z.infer<typeof BotToneFileSchema>;

export const BotToneGetResponseSchema = z.object({
  botId: z.string().min(1),
  tone: BotToneFileSchema.nullable(),
});
export type BotToneGetResponse = z.infer<typeof BotToneGetResponseSchema>;

export const BotTonePutRequestSchema = z.object({
  fileName: z.string().min(1),
  content: z.string().min(1),
});
export type BotTonePutRequest = z.infer<typeof BotTonePutRequestSchema>;

export const BotTonePutResponseSchema = z.object({
  ok: z.literal(true),
  botId: z.string().min(1),
  tone: BotToneFileSchema,
});
export type BotTonePutResponse = z.infer<typeof BotTonePutResponseSchema>;

export const BotToneDeleteResponseSchema = z.object({
  ok: z.literal(true),
  botId: z.string().min(1),
  removed: z.boolean(),
});
export type BotToneDeleteResponse = z.infer<typeof BotToneDeleteResponseSchema>;

export const BotPersonaPatchRequestSchema = z.object({
  role: z.string().min(1).optional(),
  instructionsMd: z.string().optional(),
});
export type BotPersonaPatchRequest = z.infer<typeof BotPersonaPatchRequestSchema>;

export const BotPersonaPatchBotSchema = z
  .object({
    botId: z.string().min(1),
    role: z.string().optional(),
    instructionsMd: z.string().nullable().optional(),
  })
  .passthrough();
export type BotPersonaPatchBot = z.infer<typeof BotPersonaPatchBotSchema>;

export const BotPersonaPatchResponseSchema = z.object({
  bot: BotPersonaPatchBotSchema,
});
export type BotPersonaPatchResponse = z.infer<typeof BotPersonaPatchResponseSchema>;
