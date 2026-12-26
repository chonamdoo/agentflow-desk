import { z } from "zod";

export const BotBackup = z.object({
  backupId: z.string().min(1),
  fileName: z.string().min(1),
  byteLen: z.number().int().nonnegative(),
  modifiedAt: z.number().int().nonnegative().optional(),
  ok: z.boolean(),
});
export type BotBackup = z.infer<typeof BotBackup>;

export const BotBackupsResponse = z.object({ backups: z.array(BotBackup) });
export type BotBackupsResponse = z.infer<typeof BotBackupsResponse>;
