import type { RateLimitsResponse, RateLimitWindow } from "@codeden/contracts";
import type { MessageKey } from "@/lib/i18n";
import { currentLimit } from "./format";

type Entry = NonNullable<RateLimitsResponse["summary"]>["entries"][number];

export type Account = {
  entry?: Entry;
  id: string;
  label: string;
  active: boolean;
  signedOut: boolean;
  windows: RateLimitWindow[];
};

export type Service = { displayName?: string; provider: string; accounts: Account[] };

export function accountStatusKey(account: Account): MessageKey {
  const entry = account.entry;
  if (
    account.signedOut ||
    entry?.state === "needs_login" ||
    entry?.unavailableReason === "auth_failed"
  ) {
    return "subscriptions.login";
  }
  if (entry?.state === "unmetered") return "subscriptions.unmetered";
  if (
    entry?.state === "expired" ||
    entry?.state === "stale" ||
    entry?.validity === "expired" ||
    entry?.validity === "stale"
  ) {
    return "subscriptions.stale";
  }
  if (entry?.state === "limited" || entry?.state === "restricted") {
    return "subscriptions.limited";
  }
  if (entry?.state === "manual_only" || entry?.unavailableReason === "manual_only") {
    return "subscriptions.manualOnly";
  }
  if (entry?.unavailableReason === "not_supported") {
    return "subscriptions.notSupported";
  }
  return "subscriptions.unknown";
}

function isRefreshableHostAccount(account: Account): boolean {
  const entry = account.entry;
  if (!entry || entry.source !== "host" || account.signedOut || entry.state === "unmetered") {
    return false;
  }
  if (typeof entry.manualRefreshAllowed === "boolean") {
    return entry.manualRefreshAllowed;
  }
  return entry.unavailableReason === "manual_only";
}

export function refreshableHostServices(services: readonly Service[]): Service[] {
  return services.filter((service) => service.accounts.some(isRefreshableHostAccount));
}

export function summaryServices(
  data: RateLimitsResponse,
  activeId: string | null | undefined,
  now: number,
  hostLabel: string,
  scope: "summary" | "periods" = "summary",
) {
  const services = new Map<string, Service>();
  for (const entry of data.summary?.entries ?? []) {
    const { provider, accountId, displayName } = entry;
    const service: Service = services.get(provider) ?? { provider, displayName, accounts: [] };
    const signedOut = entry.state === "needs_login" || entry.unavailableReason === "auth_failed";
    const hasPairedLimiting =
      entry.limitingWindowId !== undefined ||
      entry.limitingRemainingPercent !== undefined ||
      entry.limitingResetsAt !== undefined;
    const effectiveWindowId = hasPairedLimiting ? (entry.limitingWindowId ?? null) : entry.windowId;
    const effectiveResetsAt = hasPairedLimiting ? (entry.limitingResetsAt ?? null) : entry.resetsAt;
    const effectiveRemaining = hasPairedLimiting
      ? entry.limitingRemainingPercent !== undefined && entry.limitingRemainingPercent !== null
        ? Math.max(0, Math.min(100, Math.round(entry.limitingRemainingPercent)))
        : null
      : entry.remainingPercent;
    const resetExpired = effectiveResetsAt !== null && !(Date.parse(effectiveResetsAt) > now);
    const validityExpired = entry.validity === "expired" || entry.validity === "stale";
    const validityUnavailable = entry.validity === "unavailable";
    const expired = resetExpired || validityExpired;
    const windows =
      entry.state === "available" &&
      !signedOut &&
      !validityExpired &&
      !validityUnavailable &&
      (!resetExpired || scope === "periods")
        ? data.windows.filter(
            (w) =>
              w.provider === provider &&
              w.accountId === accountId &&
              (!resetExpired || w.windowId !== effectiveWindowId) &&
              currentLimit(w, now),
          )
        : [];
    const normalizedEntry: Entry = signedOut
      ? {
          ...entry,
          remainingPercent: null,
          ...(hasPairedLimiting
            ? {
                limitingWindowId: null,
                limitingRemainingPercent: null,
                limitingResetsAt: null,
                limitingUsedPercentAt: null,
              }
            : {}),
        }
      : expired
        ? {
            ...entry,
            state: entry.validity === "stale" || entry.state === "stale" ? "stale" : "expired",
            remainingPercent: null,
            ...(hasPairedLimiting
              ? {
                  limitingWindowId: null,
                  limitingRemainingPercent: null,
                  limitingResetsAt: null,
                }
              : {}),
          }
        : validityUnavailable && entry.state === "available"
          ? {
              ...entry,
              state: "unknown",
              remainingPercent: null,
              ...(hasPairedLimiting
                ? {
                    limitingWindowId: null,
                    limitingRemainingPercent: null,
                    limitingResetsAt: null,
                  }
                : {}),
            }
          : hasPairedLimiting
            ? {
                ...entry,
                windowId: effectiveWindowId,
                resetsAt: effectiveResetsAt,
                remainingPercent: effectiveRemaining,
              }
            : entry;
    const row: Account = {
      id: accountId,
      label: entry.accountLabel ?? (entry.source === "host" ? hostLabel : displayName),
      active: activeId === accountId,
      signedOut,
      windows,
      entry: normalizedEntry,
    };
    if (row.active) service.accounts.unshift(row);
    else service.accounts.push(row);
    services.set(provider, service);
  }
  return [...services.values()];
}
