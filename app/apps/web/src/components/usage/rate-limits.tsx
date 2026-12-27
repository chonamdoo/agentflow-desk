import type { RateLimitsResponse, RateLimitWindow } from "@codeden/contracts";
import { Gauge } from "lucide-react";
import { ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { useI18n } from "@/lib/i18n";
import { useCachedProviders } from "@/lib/queries";
import { resolveProviderDisplayName } from "./format";
import { QuotaWindowRow } from "./quota-window";

interface AccountWindowGroup {
  key: string;
  provider: RateLimitWindow["provider"];
  accountId: string;
  accountLabel: string | null;
  windows: RateLimitWindow[];
}

function groupRateLimitWindows(windows: readonly RateLimitWindow[]): AccountWindowGroup[] {
  const byKey = new Map<string, AccountWindowGroup>();
  for (const w of windows) {
    const accountId = w.accountId ?? "";
    const key = `${w.provider}:${accountId}`;
    const trimmedLabel = w.accountLabel?.trim() || null;
    const existing = byKey.get(key);
    if (existing) {
      existing.windows.push(w);
      if (!existing.accountLabel && trimmedLabel) {
        existing.accountLabel = trimmedLabel;
      }
    } else {
      byKey.set(key, {
        key,
        provider: w.provider,
        accountId,
        accountLabel: trimmedLabel,
        windows: [w],
      });
    }
  }
  return [...byKey.values()];
}

function formatAccountHeading(
  group: AccountWindowGroup,
  multiAccount: boolean,
  providers: readonly { readonly id: string; readonly displayName?: string }[],
  hostLabel: string,
): string {
  const providerName = resolveProviderDisplayName(group.provider, providers);
  if (group.accountLabel) {
    return group.accountLabel.startsWith(providerName)
      ? group.accountLabel
      : `${providerName} · ${group.accountLabel}`;
  }
  const hasExplicitId = group.accountId.length > 0 && !group.accountId.startsWith("default:");
  if (multiAccount || hasExplicitId) {
    return `${providerName} · ${group.accountId || hostLabel}`;
  }
  return providerName;
}

export function RateLimitMeters({ data }: { data: RateLimitsResponse | undefined }) {
  const { t } = useI18n();
  const now = useNow();
  const providers = useCachedProviders() ?? [];
  const windows = data?.windows ?? [];
  const groups = groupRateLimitWindows(windows);
  if (!data || groups.length === 0) {
    return (
      <div className="well flex items-start gap-3 border-dashed p-4 text-xs text-fg3">
        <Gauge className="mt-0.5 size-4 shrink-0 text-fg4" />
        <p>{t("usage.limits.empty")}</p>
      </div>
    );
  }
  const accountsPerProvider = new Map<string, number>();
  for (const group of groups) {
    accountsPerProvider.set(group.provider, (accountsPerProvider.get(group.provider) ?? 0) + 1);
  }
  return (
    <div className="space-y-3" data-testid="rate-limit-meters">
      <div className="grid grid-cols-[minmax(0,1fr)] gap-3.5 md:grid-cols-2">
        {groups.map((group) => {
          const billing = data.billing[group.provider];
          const multiAccount = (accountsPerProvider.get(group.provider) ?? 0) > 1;
          const heading = formatAccountHeading(
            group,
            multiAccount,
            providers,
            t("subscriptions.host"),
          );
          return (
            <div
              key={group.key}
              data-testid="rate-limit-account-card"
              className="space-y-4 rounded-[var(--r-lg)] bg-[var(--card)] p-5 shadow-[var(--lift-1)]"
            >
              <div className="flex items-center gap-2">
                <ProviderMark
                  provider={group.provider}
                  className="size-5 text-[length:var(--t-2xs)]"
                />
                <span className="t-ui font-semibold text-fg">{heading}</span>
                <span className="chip ml-auto px-2.5 py-0.5 text-3xs">
                  {t(
                    billing === "subscription"
                      ? "usage.limits.subscription"
                      : billing === "api"
                        ? "usage.limits.apiKey"
                        : "usage.limits.loginUnknown",
                  )}
                </span>
              </div>
              {group.windows.map((w) => (
                <QuotaWindowRow
                  key={`${w.provider}:${w.accountId ?? ""}:${w.windowId}`}
                  window={w}
                  owner={heading}
                  now={now}
                />
              ))}
            </div>
          );
        })}
      </div>
      <p className="max-w-[72ch] text-2xs text-fg3">{t("usage.limits.noBar")}</p>
    </div>
  );
}
