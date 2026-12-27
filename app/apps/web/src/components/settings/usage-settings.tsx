import type { RateLimitWindow } from "@codeden/contracts";
import { Link, useLocation } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, RefreshCw } from "lucide-react";
import { type ReactNode, useId, useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { useRateLimits, useRefreshHostRateLimits } from "@/components/usage/api";
import {
  isFiveHourWindow,
  quotaPeriod,
  resolveProviderDisplayName,
} from "@/components/usage/format";
import { QuotaWindowRow } from "@/components/usage/quota-window";
import {
  type Account,
  accountStatusKey,
  refreshableHostServices,
  summaryServices,
} from "@/components/usage/summary-services";
import { useI18n } from "@/lib/i18n";
import { useCachedProviders, useSnapshotData } from "@/lib/queries";

declare module "@tanstack/react-router" {
  interface HistoryState {
    settingsSessionId?: string;
  }
}

function Disclosure({
  label,
  children,
  initial,
}: {
  label: ReactNode;
  children: ReactNode;
  initial: boolean;
}) {
  const [open, setOpen] = useState(initial);
  const id = useId();
  return (
    <div>
      <button
        type="button"
        className="nara-row nara-focus-inset group min-h-[var(--sz-control-lg)]! font-semibold text-[var(--fg2)] [overflow-wrap:anywhere]"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen((v) => !v)}
      >
        {label}
        <ChevronDown
          aria-hidden="true"
          className="size-[var(--sz-icon-md)] shrink-0 group-aria-expanded:rotate-180"
        />
      </button>
      <div id={id} hidden={!open}>
        {children}
      </div>
    </div>
  );
}

function AccountLimits({
  account,
  windows,
  now,
}: {
  account: Account;
  windows: readonly RateLimitWindow[];
  now: number;
}) {
  const { t, lang } = useI18n();
  const entry = account.entry;
  const reached = entry?.state === "limited" || entry?.state === "restricted";
  const readings =
    reached && !account.signedOut
      ? windows.filter((w) => w.provider === entry.provider && w.accountId === account.id)
      : account.windows;
  const periods = readings
    .filter((w) => w.windowId.trim() && quotaPeriod(w, lang).trim())
    .sort((a, b) => Number(isFiveHourWindow(b.windowId)) - Number(isFiveHourWindow(a.windowId)));
  if (!periods.length) {
    return (
      <p>
        {entry?.state === "available" && entry.remainingPercent !== null
          ? t("subscriptions.remaining", { pct: entry.remainingPercent })
          : t(accountStatusKey(account))}
      </p>
    );
  }
  return periods.map((w) => (
    <QuotaWindowRow key={w.windowId} window={w} owner={account.label} now={now} />
  ));
}

function SubscriptionUsage() {
  const { t } = useI18n();
  const providers = useCachedProviders();
  const sessionId = useLocation({ select: (l) => l.state.settingsSessionId });
  const session = useSnapshotData(
    (s) => s.sessions.find((row) => row.id === sessionId && !row.archivedAt),
    undefined,
  );
  const now = useNow();
  const { data, isError } = useRateLimits();
  const refresh = useRefreshHostRateLimits();
  if (!data) {
    if (isError) return <p role="alert">{t("subscriptions.failed")}</p>;
    return <p role="status">{t("settings.usage.loading")}</p>;
  }
  const services = summaryServices(
    data,
    session?.accountId,
    now,
    t("subscriptions.host"),
    "periods",
  );
  if (!services.length) return <p>{t("settings.usage.unavailable")}</p>;
  const refreshableHosts = refreshableHostServices(services);
  const refreshHostLabel = refreshableHosts
    .map(
      (service) => service.displayName ?? resolveProviderDisplayName(service.provider, providers),
    )
    .join(", ");
  const current = services.find(
    (s) => s.provider === session?.provider && s.accounts.some((a) => a.active),
  );
  return (
    <>
      {refreshableHosts.length > 0 && (
        <div className="space-y-[var(--s1u)]">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={refresh.isPending}
            onClick={() => {
              if (!refresh.isPending) refresh.mutate();
            }}
          >
            <RefreshCw className={refresh.isPending ? "animate-spin" : undefined} />
            {refresh.isPending
              ? t("subscriptions.refreshingHost", { host: refreshHostLabel })
              : t("subscriptions.refreshHost", { host: refreshHostLabel })}
          </Button>
          {refresh.isError && (
            <p role="alert" className="text-xs text-[var(--failed)]">
              {t("subscriptions.refreshFailed")}
            </p>
          )}
        </div>
      )}
      {services.map((service) => {
        const { provider, displayName, accounts } = service;
        const active = current === service;
        return (
          <Disclosure
            key={provider}
            initial={active || (!current && service === services[0])}
            label={
              <>
                <ProviderMark provider={provider} />
                <span>{displayName ?? resolveProviderDisplayName(provider, providers)}</span>
                <span>{t("settings.usage.accounts", { count: accounts.length })}</span>
              </>
            }
          >
            {accounts.map((a, index) => (
              <Disclosure
                key={a.id}
                initial={index === 0}
                label={
                  <>
                    <span>{a.label}</span>
                    {active && a.active && (
                      <span className="text-xs text-fg3">{t("settings.usage.current")}</span>
                    )}
                  </>
                }
              >
                <div className="space-y-[var(--s3u)] pb-[var(--s3u)] text-ui text-fg3 [overflow-wrap:anywhere]">
                  <AccountLimits account={a} windows={data.windows} now={now} />
                </div>
              </Disclosure>
            ))}
          </Disclosure>
        );
      })}
    </>
  );
}

export function UsageSettings() {
  const { t } = useI18n();
  const linkClass =
    "nara-row nara-focus-inset inline-flex min-h-[var(--sz-control-lg)]! w-auto gap-[var(--s1u)] font-semibold text-[var(--fg2)]";
  return (
    <section className="min-w-0" data-testid="settings-usage">
      <h2 className="text-ui font-semibold text-[var(--tile-fg)]">
        {t("settings.usage.subscription")}
      </h2>
      <Link to="/reports" className={linkClass}>
        {t("subscriptions.reports")}
        <ChevronRight aria-hidden="true" className="size-[var(--sz-icon-md)]" />
      </Link>
      <SubscriptionUsage />
      <Link to="/reports" hash="usage-budgets" className={linkClass}>
        {t("settings.usage.budget")}
        <ChevronRight aria-hidden="true" className="size-[var(--sz-icon-md)]" />
      </Link>
    </section>
  );
}
