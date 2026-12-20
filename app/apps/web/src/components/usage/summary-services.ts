import type { RateLimitsResponse, RateLimitWindow } from "@codeden/contracts";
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
    const expired = entry.resetsAt !== null && !(Date.parse(entry.resetsAt) > now);
    const windows =
      entry.state === "available" && (!expired || scope === "periods")
        ? data.windows.filter(
            (w) =>
              w.provider === provider &&
              w.accountId === accountId &&
              (!expired || w.windowId !== entry.windowId) &&
              currentLimit(w, now),
          )
        : [];
    const row: Account = {
      id: accountId,
      label: entry.accountLabel ?? (entry.source === "host" ? hostLabel : displayName),
      active: activeId === accountId,
      signedOut: false,
      windows,
      entry: expired ? { ...entry, state: "expired", remainingPercent: null } : entry,
    };
    if (row.active) service.accounts.unshift(row);
    else service.accounts.push(row);
    services.set(provider, service);
  }
  return [...services.values()];
}
