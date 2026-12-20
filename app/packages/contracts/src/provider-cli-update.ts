import { z } from "zod";

export const ProviderCliUpdateOutcome = z.enum(["updated", "unchanged", "failed", "unknown"]);
export type ProviderCliUpdateOutcome = z.infer<typeof ProviderCliUpdateOutcome>;

export const ProviderCliUpdateState = z.enum(["idle", "updating"]);
export type ProviderCliUpdateState = z.infer<typeof ProviderCliUpdateState>;

export const ProviderCliUpdateTrigger = z.enum(["manual", "auto", "unknown"]).catch("unknown");
export type ProviderCliUpdateTrigger = z.infer<typeof ProviderCliUpdateTrigger>;

export const ProviderCliUpdateCheckStatus = z.enum([
  "up_to_date",
  "update_available",
  "unavailable",
  "unsupported_install_method",
  "unknown",
]);
export type ProviderCliUpdateCheckStatus = z.infer<typeof ProviderCliUpdateCheckStatus>;

export const ProviderCliUpdateSummaryDisplayState = z
  .enum([
    "up_to_date",
    "update_available",
    "unavailable",
    "unsupported_install_method",
    "updating",
    "unknown",
  ])
  .catch("unknown");
export type ProviderCliUpdateSummaryDisplayState = z.infer<
  typeof ProviderCliUpdateSummaryDisplayState
>;

export const ProviderCliUpdateSummaryItem = z.object({
  provider: z.string(),
  currentVersion: z.string().nullable().optional().default(null),
  latestVersion: z.string().nullable().optional().default(null),
  displayState: ProviderCliUpdateSummaryDisplayState,
  checkedAt: z.string().nullable().optional().default(null),
});
export type ProviderCliUpdateSummaryItem = z.infer<typeof ProviderCliUpdateSummaryItem>;

export const ProviderCliUpdateOutcomeDetail = z.enum([
  "upgraded",
  "unchanged",
  "downgraded",
  "binary_path_changed",
  "auth_or_source_error",
  "transient_network",
  "timeout",
  "estop_active",
  "server_restarted",
  "nonzero_exit",
  "version_unparseable",
  "unknown",
]);
export type ProviderCliUpdateOutcomeDetail = z.infer<typeof ProviderCliUpdateOutcomeDetail>;

export const ProviderCliUpdateFailureClass = z
  .enum(["transient", "permanent", "uncertain", "unknown"])
  .catch("unknown");
export type ProviderCliUpdateFailureClass = z.infer<typeof ProviderCliUpdateFailureClass>;

export const ProviderCliPostUpdateCheckStatus = z.enum(["passed", "degraded", "unverified"]);
export type ProviderCliPostUpdateCheckStatus = z.infer<typeof ProviderCliPostUpdateCheckStatus>;

export const ProviderCliUpdateDeferReason = z
  .enum([
    "af_run_active",
    "provider_turn_running",
    "approval_pending",
    "auth_in_progress",
    "state_unknown",
    "release_soak_pending",
    "retry_backoff",
    "host_boot_hold",
    "estop_active",
    "provider_disabled",
    "not_installed",
    "unsupported_install_method",
    "update_in_progress",
    "unknown",
  ])
  .catch("unknown");
export type ProviderCliUpdateDeferReason = z.infer<typeof ProviderCliUpdateDeferReason>;

export const ProviderCliAutoUpdateStatus = z.object({
  enabled: z.boolean().default(false),
  effectiveEnabled: z.boolean().default(false),
  eligible: z.boolean().default(false),
  deferReason: z.string().nullable().optional().default(null),
  nextEligibleAt: z.string().nullable().optional().default(null),
  retryCount: z.number().int().nonnegative().optional().default(0),
  maxRetries: z.number().int().nonnegative().optional().default(1),
  autoPausedReason: z.string().nullable().optional().default(null),
});
export type ProviderCliAutoUpdateStatus = z.infer<typeof ProviderCliAutoUpdateStatus>;

export const ProviderCliPostUpdateCheck = z.object({
  status: ProviderCliPostUpdateCheckStatus.catch("unverified"),
  issues: z.array(z.string()).default([]),
});
export type ProviderCliPostUpdateCheck = z.infer<typeof ProviderCliPostUpdateCheck>;

export const ProviderCliUpdateRecord = z.object({
  startedAt: z.string(),
  finishedAt: z.string(),
  outcome: ProviderCliUpdateOutcome.catch("unknown"),
  beforeVersion: z.string().nullable(),
  afterVersion: z.string().nullable(),
  exitCode: z.number().int().nullable(),
  detail: z
    .string()
    .nullable()
    .optional()
    .transform((value) => value ?? ""),
  trigger: ProviderCliUpdateTrigger.nullable().optional(),
  targetVersion: z.string().nullable().optional(),
  outcomeDetail: ProviderCliUpdateOutcomeDetail.catch("unknown").nullable().optional(),
  failureClass: ProviderCliUpdateFailureClass.nullable().optional(),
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
  checkStatus: ProviderCliUpdateCheckStatus.catch("unavailable").nullable().optional(),
  latestPublishedAt: z.string().nullable().optional(),
  checkedAt: z.string().nullable().optional(),
  installMethod: z.string().nullable().optional(),
  executablePath: z.string().nullable().optional(),
  autoUpdate: ProviderCliAutoUpdateStatus.nullable().optional(),
  postUpdateCheck: ProviderCliPostUpdateCheck.nullable().optional(),
});
export type ProviderCliUpdateStatus = z.infer<typeof ProviderCliUpdateStatus>;

export const ProviderCliUpdateTriggerResponse = ProviderCliUpdateStatus;
export type ProviderCliUpdateTriggerResponse = z.infer<typeof ProviderCliUpdateTriggerResponse>;
