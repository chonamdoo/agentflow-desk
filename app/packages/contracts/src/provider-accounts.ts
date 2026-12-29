import { z } from "zod";
import { ProviderId, ReasoningEffort, Timestamp } from "./common";
import { ProviderAccountCapabilities } from "./provider-login";
import {
  OptionalLimitingWindowSummaryShape,
  RateLimitWindow,
  validateOptionalLimitingSummaryFields,
} from "./usage";

export const ProviderAccountId = z
  .string()
  .min(1)
  .max(80)
  .regex(/^[a-z0-9][a-z0-9:_-]{0,79}$/);
export type ProviderAccountId = z.infer<typeof ProviderAccountId>;

export const ProviderKind = ProviderId;
export type ProviderKind = z.infer<typeof ProviderKind>;

export const AccountAuthMode = z.enum(["subscription_cli", "api_key", "local_none"]);
export type AccountAuthMode = z.infer<typeof AccountAuthMode>;

export const ProfileIsolation = z.enum(["host_default", "isolated_dir"]);
export type ProfileIsolation = z.infer<typeof ProfileIsolation>;

export const AccountAuthState = z.enum([
  "ready",
  "not_connected",
  "needs_login",
  "missing_key",
  "expiring",
  "error",
  "unknown",
]);
export type AccountAuthState = z.infer<typeof AccountAuthState>;

export const HostCompatibility = z.enum(["local_and_cloud", "local_only"]);
export type HostCompatibility = z.infer<typeof HostCompatibility>;

export const AccountVerificationState = z
  .enum(["verified", "unverified", "needs_login", "unsupported"])
  .catch("unverified");
export type AccountVerificationState = z.infer<typeof AccountVerificationState>;

export const AccountIsolationStatus = z
  .enum(["isolated_verified", "host_shared", "unsupported", "unverified"])
  .catch("unverified");
export type AccountIsolationStatus = z.infer<typeof AccountIsolationStatus>;

export const AccountIdentitySource = z
  .enum(["cli_status", "official_cli", "acp_session", "none"])
  .catch("none");
export type AccountIdentitySource = z.infer<typeof AccountIdentitySource>;

export const AccountFailureClass = z.enum([
  "host_disconnect",
  "browser_auth_failed",
  "mobile_unpaired",
  "cli_auth_expired",
  "auth_check_delayed",
  "network_error",
  "os_keychain_locked",
  "account_org_mismatch",
  "model_restricted",
  "workspace_permission_denied",
  "subscription_limit_exhausted",
  "usage_api_failed",
  "billing_inactive",
]);
export type AccountFailureClass = z.infer<typeof AccountFailureClass>;

export const AccountRecheckBackoff = z.object({
  attempt: z.int().nonnegative(),
  maxAttempts: z.int().nonnegative(),
  nextRetryAt: Timestamp.nullable().optional(),
  manualRecheckRequired: z.boolean().default(false),
});
export type AccountRecheckBackoff = z.infer<typeof AccountRecheckBackoff>;

export const AccountUsageDataSource = z.enum([
  "official_cli",
  "rate_limit_header",
  "local_ledger",
  "unavailable",
]);
export type AccountUsageDataSource = z.infer<typeof AccountUsageDataSource>;

export const AccountUsageValidity = z.enum(["fresh", "stale", "expired", "unavailable"]);
export type AccountUsageValidity = z.infer<typeof AccountUsageValidity>;

export const AccountUsageUnavailableReason = z.enum([
  "not_supported",
  "identity_unverified",
  "auth_failed",
  "manual_only",
  "rate_limited",
  "fetch_failed",
]);
export type AccountUsageUnavailableReason = z.infer<typeof AccountUsageUnavailableReason>;

export const AccountUsageMeta = z
  .object({
    dataSource: AccountUsageDataSource,
    fetchedAt: Timestamp.nullable().optional(),
    nextFetchAllowedAt: Timestamp.nullable().optional(),
    resetsAt: Timestamp.nullable().optional(),
    validity: AccountUsageValidity,
    unavailableReason: AccountUsageUnavailableReason.nullable().optional(),
    minIntervalSeconds: z.int().nonnegative().optional(),
    ...OptionalLimitingWindowSummaryShape,
  })
  .superRefine((value, ctx) => {
    validateOptionalLimitingSummaryFields(value, ctx);
  });
export type AccountUsageMeta = z.infer<typeof AccountUsageMeta>;

export const ProviderAccount = z.object({
  id: ProviderAccountId,
  providerKind: ProviderKind,
  label: z.string().trim().min(1).max(60),
  defaultDisplayNumber: z.int().positive().optional(),
  displayAlias: z.string().trim().max(14).nullable().optional(),
  authGeneration: z.int().nonnegative().optional(),
  authMode: AccountAuthMode,
  profileIsolation: ProfileIsolation,
  profileDir: z.string().min(1).nullable(),
  vaultSecretRef: z.string().min(1).nullable(),
  endpointUrl: z.string().min(1).nullable(),
  enabled: z.boolean(),
  priority: z.int().nonnegative(),
  defaultModel: z.string().min(1).nullable(),
  defaultEffort: ReasoningEffort.nullable(),
  createdAt: Timestamp,
  updatedAt: Timestamp,
  archivedAt: Timestamp.nullable(),
});
export type ProviderAccount = z.infer<typeof ProviderAccount>;

export const AccountQuotaSnapshot = z
  .object({
    windows: z.array(RateLimitWindow),
    worstRemainingPercent: z.number().min(0).max(100).nullable(),
    status: z
      .enum([
        "ok",
        "warning",
        "limited",
        "restricted",
        "stale",
        "expired",
        "unknown",
        "manual_only",
      ])
      .catch("unknown"),
    resetsAt: Timestamp.nullable(),
    ...OptionalLimitingWindowSummaryShape,
  })
  .superRefine((value, ctx) => {
    validateOptionalLimitingSummaryFields(value, ctx);
  });
export type AccountQuotaSnapshot = z.infer<typeof AccountQuotaSnapshot>;

export const ProviderAccountStatus = z.object({
  accountId: ProviderAccountId,
  authState: AccountAuthState,
  verificationState: AccountVerificationState.optional(),
  isolationStatus: AccountIsolationStatus.optional(),
  identitySource: AccountIdentitySource.optional(),
  identitySubject: z.string().nullable().optional(),
  identityOrg: z.string().nullable().optional(),
  authGeneration: z.int().nonnegative().optional(),
  failureClass: z.string().nullable().optional(),
  recheckBackoff: AccountRecheckBackoff.nullable().optional(),
  usage: AccountUsageMeta.nullable().optional(),
  accountEmail: z.string().nullable(),
  loginExpiresAt: Timestamp.nullable(),
  quotaSnapshot: AccountQuotaSnapshot,
  cooldownUntil: Timestamp.nullable(),
  lastCheckedAt: Timestamp.nullable(),
  hostCompatibility: HostCompatibility,
  errorMessage: z.string().nullable().optional(),
});
export type ProviderAccountStatus = z.infer<typeof ProviderAccountStatus>;

export const ProviderAccountWithStatus = z.object({
  account: ProviderAccount,
  status: ProviderAccountStatus,
});
export type ProviderAccountWithStatus = z.infer<typeof ProviderAccountWithStatus>;

export const HostDeploymentKind = z.enum(["local_mac", "cloud_vm", "local_other"]);
export type HostDeploymentKind = z.infer<typeof HostDeploymentKind>;

export const ProviderAccountsListResponse = z.object({
  accounts: z.array(ProviderAccountWithStatus),
  hostKind: HostDeploymentKind,
  isBOff: z.boolean(),
  loginSessionSupported: z.boolean().optional(),
  accountCapabilitiesByProvider: z.record(z.string(), ProviderAccountCapabilities).optional(),
});
export type ProviderAccountsListResponse = z.infer<typeof ProviderAccountsListResponse>;

export const PROACTIVE_SWITCH_REMAINING_PCT_MIN = 1;
export const PROACTIVE_SWITCH_REMAINING_PCT_MAX = 50;

export const OwnerAutoRotatePolicy = z.object({
  ownerAutoRotate: z.boolean().catch(false),
  proactiveSwitchRemainingPct: z
    .int()
    .min(PROACTIVE_SWITCH_REMAINING_PCT_MIN)
    .max(PROACTIVE_SWITCH_REMAINING_PCT_MAX)
    .nullable()
    .catch(null),
});
export type OwnerAutoRotatePolicy = z.infer<typeof OwnerAutoRotatePolicy>;

export const CreateProviderAccountRequest = z
  .object({
    providerKind: ProviderKind,
    label: z.string().trim().min(1).max(60).optional(),
    displayAlias: z.string().trim().max(14).nullable().optional(),
    authMode: AccountAuthMode,
    apiKey: z.string().trim().min(1).max(4096).optional(),
    endpointUrl: z.string().trim().min(1).max(2048).nullable().optional(),
    defaultModel: z.string().trim().min(1).nullable().optional(),
    defaultEffort: ReasoningEffort.nullable().optional(),
    enabled: z.boolean().optional(),
  })
  .superRefine((val, ctx) => {
    if (val.authMode === "api_key" && !val.apiKey) {
      ctx.addIssue({
        code: "custom",
        path: ["apiKey"],
        message: "apiKey is required when authMode is api_key",
      });
    }
    if (val.authMode !== "api_key" && val.apiKey !== undefined) {
      ctx.addIssue({
        code: "custom",
        path: ["apiKey"],
        message: "apiKey is only allowed when authMode is api_key",
      });
    }
  });
export type CreateProviderAccountRequest = z.infer<typeof CreateProviderAccountRequest>;

export const UpdateProviderAccountRequest = z.object({
  label: z.string().trim().min(1).max(60).optional(),
  displayAlias: z.string().trim().max(14).nullable().optional(),
  enabled: z.boolean().optional(),
  defaultModel: z.string().trim().min(1).nullable().optional(),
  defaultEffort: ReasoningEffort.nullable().optional(),
  endpointUrl: z.string().trim().min(1).max(2048).nullable().optional(),
  apiKey: z.string().trim().min(1).max(4096).optional(),
  profileDir: z.string().trim().min(1).max(1024).nullable().optional(),
});
export type UpdateProviderAccountRequest = z.infer<typeof UpdateProviderAccountRequest>;

export const ProviderAccountImpactProject = z.object({
  projectId: z.string().min(1),
  name: z.string().min(1),
});
export type ProviderAccountImpactProject = z.infer<typeof ProviderAccountImpactProject>;

export const ProviderAccountImpactScheduledJob = z.object({
  id: z.string().min(1),
  name: z.string().min(1),
  botId: z.string().nullable().optional(),
  schedule: z.string().nullable().optional(),
});
export type ProviderAccountImpactScheduledJob = z.infer<typeof ProviderAccountImpactScheduledJob>;

export const ProviderAccountImpactAutomation = z.object({
  id: z.string().min(1),
  kind: z.string().min(1),
  name: z.string().min(1),
});
export type ProviderAccountImpactAutomation = z.infer<typeof ProviderAccountImpactAutomation>;

export const ProviderAccountImpactResponse = z.object({
  accountId: ProviderAccountId,
  provider: ProviderKind,
  affectedProjects: z.array(ProviderAccountImpactProject).default([]),
  affectedScheduledJobs: z.array(ProviderAccountImpactScheduledJob).default([]),
  affectedAutomations: z.array(ProviderAccountImpactAutomation).default([]),
  blockingWork: z.object({
    runningTurns: z.int().nonnegative().default(0),
    pendingApprovals: z.int().nonnegative().default(0),
  }),
  preservedRecords: z.object({
    sessionCount: z.int().nonnegative().default(0),
    usageRecordCount: z.int().nonnegative().optional(),
    usageRecordsPreserved: z.boolean().default(true),
  }),
  capabilities: z.object({
    individualLogoutSupported: z.boolean().default(false),
    disconnectSupported: z.boolean().default(true),
  }),
});
export type ProviderAccountImpactResponse = z.infer<typeof ProviderAccountImpactResponse>;

export const ProviderAccountLogoutResponse = z.object({
  ok: z.boolean(),
  accountId: ProviderAccountId,
  authGeneration: z.int().nonnegative().optional(),
  verificationState: AccountVerificationState.optional(),
});
export type ProviderAccountLogoutResponse = z.infer<typeof ProviderAccountLogoutResponse>;

export const ReorderProviderAccountsRequest = z.object({
  orderedIds: z.array(ProviderAccountId).min(1).max(64),
});
export type ReorderProviderAccountsRequest = z.infer<typeof ReorderProviderAccountsRequest>;

export const AccountLoginCommandResponse = z.object({
  accountId: ProviderAccountId,
  command: z.string().min(1),
  shellCommand: z.string().min(1).optional(),
  argv: z.array(z.string().min(1)),
  envKeys: z.array(z.string().min(1)),
  env: z.record(z.string(), z.string()),
  envRemove: z.array(z.string().min(1)).optional(),
  cwd: z.string().min(1),
  profileDir: z.string().min(1),
});
export type AccountLoginCommandResponse = z.infer<typeof AccountLoginCommandResponse>;
