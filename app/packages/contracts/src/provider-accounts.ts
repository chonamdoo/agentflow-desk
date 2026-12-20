import { z } from "zod";
import { ProviderId, ReasoningEffort, Timestamp } from "./common";
import { RateLimitWindow } from "./usage";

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

export const ProviderAccount = z.object({
  id: ProviderAccountId,
  providerKind: ProviderKind,
  label: z.string().trim().min(1).max(60),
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

export const AccountQuotaSnapshot = z.object({
  windows: z.array(RateLimitWindow),
  worstRemainingPercent: z.number().min(0).max(100).nullable(),
  status: z.enum(["ok", "warning", "limited"]),
  resetsAt: Timestamp.nullable(),
});
export type AccountQuotaSnapshot = z.infer<typeof AccountQuotaSnapshot>;

export const AccountVerificationState = z.enum([
  "verified",
  "unverified",
  "needs_login",
  "unsupported",
]);
export type AccountVerificationState = z.infer<typeof AccountVerificationState>;

export const AccountIsolationStatus = z.enum([
  "isolated_verified",
  "host_shared",
  "unsupported",
  "unverified",
]);
export type AccountIsolationStatus = z.infer<typeof AccountIsolationStatus>;

export const AccountIdentitySource = z.enum(["cli_status", "acp_session", "none"]);
export type AccountIdentitySource = z.infer<typeof AccountIdentitySource>;

export const ProviderAccountStatus = z.object({
  accountId: ProviderAccountId,
  authState: AccountAuthState,
  accountEmail: z.string().nullable(),
  loginExpiresAt: Timestamp.nullable(),
  quotaSnapshot: AccountQuotaSnapshot,
  cooldownUntil: Timestamp.nullable(),
  lastCheckedAt: Timestamp.nullable(),
  hostCompatibility: HostCompatibility,
  errorMessage: z.string().nullable().optional(),
  verificationState: AccountVerificationState.optional(),
  isolationStatus: AccountIsolationStatus.optional(),
  identitySource: AccountIdentitySource.optional(),
  identitySubject: z.string().nullable().optional(),
  identityOrg: z.string().nullable().optional(),
  authGeneration: z.number().int().optional(),
  failureClass: z.string().nullable().optional(),
});
export type ProviderAccountStatus = z.infer<typeof ProviderAccountStatus>;

export const ProviderAccountLogoutResponse = z.object({
  ok: z.literal(true),
  accountId: ProviderAccountId,
  authGeneration: z.number().int(),
  verificationState: AccountVerificationState,
});
export type ProviderAccountLogoutResponse = z.infer<typeof ProviderAccountLogoutResponse>;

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
});
export type ProviderAccountsListResponse = z.infer<typeof ProviderAccountsListResponse>;

export const CreateProviderAccountRequest = z
  .object({
    providerKind: ProviderKind,
    label: z.string().trim().min(1).max(60),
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
  enabled: z.boolean().optional(),
  defaultModel: z.string().trim().min(1).nullable().optional(),
  defaultEffort: ReasoningEffort.nullable().optional(),
  endpointUrl: z.string().trim().min(1).max(2048).nullable().optional(),
  apiKey: z.string().trim().min(1).max(4096).optional(),
});
export type UpdateProviderAccountRequest = z.infer<typeof UpdateProviderAccountRequest>;

export const ReorderProviderAccountsRequest = z.object({
  orderedIds: z.array(ProviderAccountId).min(1).max(64),
});
export type ReorderProviderAccountsRequest = z.infer<typeof ReorderProviderAccountsRequest>;

export const AccountLoginCommandResponse = z.object({
  accountId: ProviderAccountId,
  command: z.string().min(1),
  argv: z.array(z.string().min(1)),
  envKeys: z.array(z.string().min(1)),
  env: z.record(z.string(), z.string()),
  cwd: z.string().min(1),
  profileDir: z.string().min(1),
});
export type AccountLoginCommandResponse = z.infer<typeof AccountLoginCommandResponse>;
