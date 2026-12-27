import { z } from "zod";

export const PROVIDER_LOGIN_CONTRACT_SCHEMA = 1;
export const PROVIDER_LOGIN_DEFAULT_TTL_SECS = 300;
export const PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS = 1_000;
export const PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS = 2_000;
export const PROVIDER_LOGIN_MAX_ID_LEN = 128;
export const PROVIDER_LOGIN_MAX_URL_LEN = 4_096;
export const PROVIDER_LOGIN_MAX_CALLBACK_CODE_LEN = 2_048;
export const PROVIDER_LOGIN_MAX_CALLBACK_STATE_LEN = 1_024;

export const PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN = "account_auto_switch_forbidden";
export const PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN =
  "account_switch_retry_transfer_forbidden";
export const PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED = "account_switch_new_session_required";

const OPAQUE_LOGIN_ID_PATTERN = /^[A-Za-z0-9._:-]+$/;

export const OpaqueLoginId = z
  .string()
  .transform((s) => s.trim())
  .pipe(z.string().min(1).max(PROVIDER_LOGIN_MAX_ID_LEN).regex(OPAQUE_LOGIN_ID_PATTERN));
export type OpaqueLoginId = z.infer<typeof OpaqueLoginId>;

export const ProviderAccountCapabilities = z.object({
  officialLogin: z.boolean().default(false),
  identityVerification: z.boolean().default(false),
  isolatedMultiProfile: z.boolean().default(false),
  individualLogout: z.boolean().default(false),
  concurrentMultiAccount: z.boolean().default(false),
  perAccountUsageSource: z.boolean().default(false),
  latestVersionCheck: z.boolean().default(false),
  optInAutoUpdate: z.boolean().default(false),
});
export type ProviderAccountCapabilities = z.infer<typeof ProviderAccountCapabilities>;

export const DEFAULT_DISABLED_PROVIDER_ACCOUNT_CAPABILITIES: ProviderAccountCapabilities = {
  officialLogin: false,
  identityVerification: false,
  isolatedMultiProfile: false,
  individualLogout: false,
  concurrentMultiAccount: false,
  perAccountUsageSource: false,
  latestVersionCheck: false,
  optInAutoUpdate: false,
};

export function supportsProviderMultiAccount(caps: Partial<ProviderAccountCapabilities>): boolean {
  return (
    caps.officialLogin === true &&
    caps.identityVerification === true &&
    caps.isolatedMultiProfile === true
  );
}

export function supportsProviderConcurrentMultiAccount(
  caps: Partial<ProviderAccountCapabilities>,
): boolean {
  return supportsProviderMultiAccount(caps) && caps.concurrentMultiAccount === true;
}

export function supportsProviderIndividualLogout(
  caps: Partial<ProviderAccountCapabilities>,
): boolean {
  return caps.isolatedMultiProfile === true && caps.individualLogout === true;
}

export const ProviderAccountIsolationStatus = z
  .enum(["isolated_verified", "host_shared", "unsupported", "unverified", "unknown"])
  .catch("unknown");
export type ProviderAccountIsolationStatus = z.infer<typeof ProviderAccountIsolationStatus>;

export const ProviderLoginVerificationState = z
  .enum(["unsupported", "unverified", "needs_login", "verified", "unknown"])
  .catch("unknown");
export type ProviderLoginVerificationState = z.infer<typeof ProviderLoginVerificationState>;

export const ProviderLoginAttemptState = z
  .enum([
    "starting",
    "awaiting_user",
    "verifying",
    "succeeded",
    "failed",
    "cancelled",
    "expired",
    "unknown",
  ])
  .catch("unknown");
export type ProviderLoginAttemptState = z.infer<typeof ProviderLoginAttemptState>;

export function isTerminalLoginAttemptState(state: ProviderLoginAttemptState): boolean {
  return (
    state === "succeeded" || state === "failed" || state === "cancelled" || state === "expired"
  );
}

export function canTransitionLoginAttemptState(
  from: ProviderLoginAttemptState,
  to: ProviderLoginAttemptState,
): boolean {
  if (from === "starting") {
    return (
      to === "awaiting_user" ||
      to === "verifying" ||
      to === "failed" ||
      to === "cancelled" ||
      to === "expired"
    );
  }
  if (from === "awaiting_user") {
    return to === "verifying" || to === "failed" || to === "cancelled" || to === "expired";
  }
  if (from === "verifying") {
    return to === "succeeded" || to === "failed" || to === "cancelled" || to === "expired";
  }
  return false;
}

export const ProviderLoginInteraction = z
  .enum(["host_browser", "host_terminal", "device_code", "copy_command", "unknown"])
  .catch("unknown");
export type ProviderLoginInteraction = z.infer<typeof ProviderLoginInteraction>;

export const ProviderLoginCopyCommandRequest = z.strictObject({
  rebind: z.boolean().optional(),
});

export const ProviderLoginStartRequest = z.strictObject({
  action: z.literal("start"),
  requestId: OpaqueLoginId,
  rebind: z.boolean().optional(),
});

export const ProviderLoginStatusRequest = z.strictObject({
  action: z.literal("status"),
  attemptId: OpaqueLoginId,
});

export const ProviderLoginCancelRequest = z.strictObject({
  action: z.literal("cancel"),
  attemptId: OpaqueLoginId,
});

export const ProviderLoginCommandRequest = z.union([
  ProviderLoginStartRequest,
  ProviderLoginStatusRequest,
  ProviderLoginCancelRequest,
  ProviderLoginCopyCommandRequest,
]);
export type ProviderLoginCommandRequest = z.infer<typeof ProviderLoginCommandRequest>;

const UNSAFE_URL_CHAR_PATTERN = /[\p{Cc}\s\\]/u;
const HTTPS_AUTHORITY_PATTERN = /^https:\/\/[^/?#@]+(?:[/?#]|$)/;

export function parseSafeLoginExternalUrl(raw: string | undefined): string | undefined {
  if (!raw || raw.length > PROVIDER_LOGIN_MAX_URL_LEN) return undefined;
  if (UNSAFE_URL_CHAR_PATTERN.test(raw) || !HTTPS_AUTHORITY_PATTERN.test(raw)) return undefined;
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    return undefined;
  }
  if (parsed.protocol !== "https:" || !parsed.hostname) return undefined;
  if (parsed.username || parsed.password) return undefined;
  return raw;
}

const ProviderLoginExternalUrl = z
  .string()
  .refine((value) => parseSafeLoginExternalUrl(value) !== undefined)
  .optional()
  .catch(undefined);

export const ProviderLoginSessionResponse = z.object({
  attemptId: z.string().min(1),
  accountId: z.string().min(1),
  state: ProviderLoginAttemptState,
  interaction: ProviderLoginInteraction,
  expiresAt: z.string().min(1),
  verificationState: ProviderLoginVerificationState,
  requestId: z.string().min(1).optional(),
  authGeneration: z.number().int().nonnegative().optional(),
  deviceUserCode: z.string().min(1).optional(),
  deviceVerificationUrl: ProviderLoginExternalUrl,
  authorizationUrl: ProviderLoginExternalUrl,
  reasonCode: z.string().min(1).optional(),
  message: z.string().optional(),
  deduplicated: z.boolean().optional(),
  recheckRequired: z.boolean().optional(),
});
export type ProviderLoginSessionResponse = z.infer<typeof ProviderLoginSessionResponse>;

const nonBlank = (max: number) => z.string().trim().min(1).max(max);

export const ProviderLoginCallbackRelayRequest = z.union([
  z.strictObject({ callbackUrl: nonBlank(PROVIDER_LOGIN_MAX_URL_LEN) }),
  z.strictObject({
    code: nonBlank(PROVIDER_LOGIN_MAX_CALLBACK_CODE_LEN),
    state: nonBlank(PROVIDER_LOGIN_MAX_CALLBACK_STATE_LEN).optional(),
  }),
  z.strictObject({ query: nonBlank(PROVIDER_LOGIN_MAX_URL_LEN) }),
]);
export type ProviderLoginCallbackRelayRequest = z.infer<typeof ProviderLoginCallbackRelayRequest>;

export const ProviderLoginCallbackRelayResponse = z.object({
  ok: z.boolean(),
  attemptId: z.string().min(1),
  outcome: z.enum(["forwarded", "relayed", "unknown"]).catch("unknown"),
  forwardedStatus: z.number().int().optional(),
  message: z.string().optional(),
});
export type ProviderLoginCallbackRelayResponse = z.infer<typeof ProviderLoginCallbackRelayResponse>;

export function matchesLoginAuthGeneration(
  response: Pick<ProviderLoginSessionResponse, "authGeneration">,
  currentGeneration: number,
): boolean {
  if (response.authGeneration === undefined) return false;
  return response.authGeneration === currentGeneration;
}

export function hasValidLoginVerificationPair(
  response: Pick<ProviderLoginSessionResponse, "state" | "verificationState">,
): boolean {
  return response.state !== "succeeded" || response.verificationState === "verified";
}

export const ProviderLoginCopyCommandResponse = z.object({
  accountId: z.string().min(1),
  command: z.string().min(1),
  shellCommand: z.string().min(1).optional(),
  argv: z.array(z.string().min(1)),
  envKeys: z.array(z.string().min(1)),
  env: z.record(z.string(), z.string()),
  envRemove: z.array(z.string().min(1)).optional(),
  cwd: z.string().min(1),
  profileDir: z.string().min(1),
});
export type ProviderLoginCopyCommandResponse = z.infer<typeof ProviderLoginCopyCommandResponse>;
