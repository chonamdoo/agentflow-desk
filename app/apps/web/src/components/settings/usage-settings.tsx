import { Link, useLocation } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, RefreshCw } from "lucide-react";
import { type ReactNode, useId, useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { Meter } from "@/components/ui/card";
import { useRateLimits, useRefreshHostRateLimits } from "@/components/usage/api";
import {
  isFiveHourWindow,
  PROVIDER_NAMES,
  quotaPeriod,
  remainingLimit,
} from "@/components/usage/format";
import {
  type Account,
  accountStatusKey,
  refreshableHostServices,
  summaryServices,
} from "@/components/usage/summary-services";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";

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
        className="group flex min-h-[var(--sz-control-lg)] w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] text-left text-ui font-semibold text-fg2 hover:bg-s1 focus-visible:outline-ring [overflow-wrap:anywhere]"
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

function AccountLimits({ account, warnPercent }: { account: Account; warnPercent: number }) {
  const { t, lang } = useI18n();
  const entry = account.entry;
  const periods = account.windows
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
  return periods.map((w) => {
    const period = quotaPeriod(w, lang);
    const pct = remainingLimit(w);
    return (
      <div key={w.windowId} className="space-y-[var(--s1u)]">
        <div className="flex flex-wrap gap-x-[var(--s2u)] text-fg">
          <span>{period}</span>
          <strong>
            {pct === null ? t("settings.usage.unavailable") : t("subscriptions.remaining", { pct })}
          </strong>
        </div>
        {pct !== null && (
          <Meter
            value={pct}
            tone={
              pct === 0
                ? "failed"
                : 100 - pct >= warnPercent || w.status === "warning"
                  ? "needs"
                  : "running"
            }
            aria-label={`${account.label} · ${period}`}
            aria-valuetext={t("subscriptions.remaining", { pct })}
          />
        )}
        <p className="text-xs">
          {w.resetsAt
            ? t("subscriptions.reset", {
                time: new Date(w.resetsAt).toLocaleString(lang, {
                  month: "numeric",
                  day: "numeric",
                  hour: "2-digit",
                  minute: "2-digit",
                }),
              })
            : t("settings.usage.noReset")}
        </p>
      </div>
    );
  });
}

function SubscriptionUsage() {
  const { t } = useI18n();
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
    .map((service) => service.displayName ?? PROVIDER_NAMES[service.provider] ?? service.provider)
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
                <span>{displayName ?? PROVIDER_NAMES[provider] ?? provider}</span>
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
                  <AccountLimits account={a} warnPercent={data.warnPercent} />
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
    "inline-flex min-h-[var(--sz-control-lg)] items-center gap-[var(--s1u)] rounded-[var(--r-md)] px-[var(--s2u)] text-ui font-semibold text-fg2 hover:bg-s1";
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
