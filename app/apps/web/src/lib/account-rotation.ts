import {
  type ProviderAccountsListResponse,
  type ProviderAccountWithStatus,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import {
  accountQuotaSummary,
  failoverSettingsKey,
  normalizeAccountFailoverProvider,
} from "@/lib/api/provider-accounts-api";

const SIGNED_OUT_STATES = new Set(["needs_login", "missing_key", "not_connected", "error"]);
const BLOCKING_FAILURES = new Set([
  "cli_auth_expired",
  "account_org_mismatch",
  "workspace_permission_denied",
]);

export async function rereadAccountFailover(queryClient: QueryClient): Promise<void> {
  await queryClient.cancelQueries({ queryKey: failoverSettingsKey });
  await queryClient.invalidateQueries({ queryKey: failoverSettingsKey });
}

export type BillingInactiveState = "blocked" | "excluded" | "continues";

export function isBillingInactive(item: Pick<ProviderAccountWithStatus, "status">): boolean {
  return item.status.failureClass === "billing_inactive";
}

function isOutOfQuota(item: ProviderAccountWithStatus, nowMs: number): boolean {
  const quota = accountQuotaSummary(item, nowMs);
  if (quota.isStaleOrExpired) return false;
  return (
    quota.isLimited ||
    quota.remainingPercent === 0 ||
    item.status.failureClass === "subscription_limit_exhausted"
  );
}

export function isAccountConnected(
  { status }: ProviderAccountWithStatus,
  nowMs = Date.now(),
): boolean {
  return (
    !SIGNED_OUT_STATES.has(status.authState) &&
    status.verificationState !== "needs_login" &&
    status.verificationState !== "unsupported" &&
    status.isolationStatus !== "unsupported" &&
    !BLOCKING_FAILURES.has(status.failureClass ?? "") &&
    (!status.loginExpiresAt || Date.parse(status.loginExpiresAt) > nowMs)
  );
}

export function isAccountUsable(item: ProviderAccountWithStatus, nowMs = Date.now()): boolean {
  const { account, status } = item;
  return (
    account.enabled &&
    account.archivedAt === null &&
    !isBillingInactive(item) &&
    status.verificationState !== "needs_login" &&
    !SIGNED_OUT_STATES.has(status.authState) &&
    !BLOCKING_FAILURES.has(status.failureClass ?? "") &&
    !isOutOfQuota(item, nowMs)
  );
}

export function isAccountRotatable(item: ProviderAccountWithStatus, nowMs = Date.now()): boolean {
  const { account, status } = item;
  return (
    isAccountUsable(item, nowMs) &&
    account.authMode === "subscription_cli" &&
    account.profileIsolation === "isolated_dir" &&
    status.isolationStatus === "isolated_verified" &&
    status.verificationState === "verified"
  );
}

export function hasNoUsableAccount(
  items: readonly ProviderAccountWithStatus[],
  nowMs = Date.now(),
): boolean {
  const enabled = items.filter(({ account }) => account.enabled && account.archivedAt === null);
  return (
    enabled.some((item) => isBillingInactive(item) || isOutOfQuota(item, nowMs)) &&
    !enabled.some((item) => isAccountUsable(item, nowMs))
  );
}

export function earliestAccountReset(
  items: readonly ProviderAccountWithStatus[],
  nowMs = Date.now(),
): string | null {
  let earliest: { at: number; raw: string } | null = null;
  for (const item of items) {
    const { account, status } = item;
    if (!account.enabled || account.archivedAt !== null) continue;
    if (isBillingInactive(item) || !isOutOfQuota(item, nowMs)) continue;
    const quota = accountQuotaSummary(item, nowMs);
    const raw = quota.hasPairedLimitingSummary
      ? quota.limitingResetsAt
      : (status.quotaSnapshot.resetsAt ?? status.usage?.resetsAt);
    const at = raw ? Date.parse(raw) : Number.NaN;
    if (raw && at > nowMs && (!earliest || at < earliest.at)) earliest = { at, raw };
  }
  return earliest?.raw ?? null;
}

export function billingInactiveState(
  autoRotate: boolean,
  sameProviderItems: readonly ProviderAccountWithStatus[],
  backupAccountIds: readonly string[] = [],
  nowMs = Date.now(),
): BillingInactiveState {
  if (!autoRotate) return "blocked";
  const inPool = ({ account }: ProviderAccountWithStatus) =>
    backupAccountIds.length === 0 || backupAccountIds.includes(account.id);
  if (sameProviderItems.some((item) => inPool(item) && isAccountRotatable(item, nowMs)))
    return "continues";
  return sameProviderItems.some((item) => isAccountUsable(item, nowMs)) ? "excluded" : "blocked";
}

export function supportsAutoRotate(
  capabilities: ProviderAccountsListResponse["accountCapabilitiesByProvider"],
  provider: string,
): boolean {
  const served = Object.entries(capabilities ?? {}).find(
    ([key]) => normalizeAccountFailoverProvider(key) === normalizeAccountFailoverProvider(provider),
  );
  return served !== undefined && supportsProviderMultiAccount(served[1]);
}

export function directionParticle(word: string): "으로" | "로" {
  const last = word.trim().at(-1) ?? "";
  if ("036".includes(last) && last !== "") return "으로";
  const code = last.charCodeAt(0) - 0xac00;
  if (!(code >= 0 && code <= 0xd7a3 - 0xac00)) return "로";
  const final = code % 28;
  return final === 0 || final === 8 ? "로" : "으로";
}
