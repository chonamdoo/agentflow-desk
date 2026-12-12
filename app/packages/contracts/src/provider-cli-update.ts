import { z } from "zod";

export const ProviderCliUpdateOutcome = z.enum(["updated", "unchanged", "failed", "unknown"]);
export type ProviderCliUpdateOutcome = z.infer<typeof ProviderCliUpdateOutcome>;

export const ProviderCliUpdateState = z.enum(["idle", "updating"]);
export type ProviderCliUpdateState = z.infer<typeof ProviderCliUpdateState>;

export const ProviderCliUpdateDeferReason = z.enum(["af_run_active", "provider_turn_running"]);
export type ProviderCliUpdateDeferReason = z.infer<typeof ProviderCliUpdateDeferReason>;

export const ProviderCliUpdateRecord = z.object({
  startedAt: z.string(),
  finishedAt: z.string(),
  outcome: ProviderCliUpdateOutcome,
  beforeVersion: z.string().nullable(),
  afterVersion: z.string().nullable(),
  exitCode: z.number().int().nullable(),
  detail: z.string(),
});
export type ProviderCliUpdateRecord = z.infer<typeof ProviderCliUpdateRecord>;

export const ProviderCliUpdateStatus = z.object({
  provider: z.string(),
  installed: z.boolean(),
  currentVersion: z.string().nullable(),
  latestVersion: z.string().nullable(),
  newVersionAvailable: z.boolean().nullable(),
  state: ProviderCliUpdateState,
  lastUpdate: ProviderCliUpdateRecord.nullable(),
  afReinstallNeeded: z.boolean(),
  afReinstallRoots: z.array(z.string()).nullable(),
});
export type ProviderCliUpdateStatus = z.infer<typeof ProviderCliUpdateStatus>;

export const ProviderCliUpdateTriggerResponse = ProviderCliUpdateStatus;
export type ProviderCliUpdateTriggerResponse = z.infer<typeof ProviderCliUpdateTriggerResponse>;
