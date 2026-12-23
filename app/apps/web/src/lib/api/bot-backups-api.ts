import { BotBackup, BotBackupsResponse } from "@codeden/contracts";
import { ApiRequestError, type Fetcher } from "./http";

export interface BotBackupsApi {
  list(): Promise<BotBackupsResponse>;
  create(): Promise<BotBackup>;
  checkRestore(fileName: string): Promise<void>;
}

export function httpBotBackupsApi(http: Fetcher): BotBackupsApi {
  return {
    list: () => http.get("/bots/backups", BotBackupsResponse.parse),
    create: () => http.post("/bots/backups", {}, BotBackup.parse),
    checkRestore: async (fileName) => {
      try {
        await http.post("/bots/backups/restore", { fileName }, (value) => value);
      } catch (error) {
        if (error instanceof ApiRequestError && error.code === "offline_restore_required") return;
        throw error;
      }
      throw new Error("The server did not ask for an offline restore");
    },
  };
}

export function mockBotBackupsApi(): BotBackupsApi {
  const backups: BotBackup[] = [];
  return {
    list: async () => ({ backups: [...backups] }),
    create: async () => {
      const modifiedAt = Date.now();
      const backup = {
        backupId: String(modifiedAt),
        fileName: `backup-${modifiedAt}.db`,
        byteLen: 4096,
        modifiedAt,
        ok: true,
      };
      backups.unshift(backup);
      return backup;
    },
    checkRestore: async () => {},
  };
}
