import type {
  ProviderAccountWithStatus,
  RateLimitsResponse,
  RateLimitWindow,
} from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ChevronRight, RefreshCw, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { Meter } from "@/components/ui/card";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useRateLimits, useRefreshHostRateLimits } from "@/components/usage/api";
import {
  currentLimit,
  isFiveHourWindow,
  quotaPeriod,
  quotaWindowPeriod,
  remainingLimit,
  resolveProviderDisplayName,
} from "@/components/usage/format";
import {
  type Account,
  accountStatusKey,
  refreshableHostServices,
  type Service,
  summaryServices,
} from "@/components/usage/summary-services";
import {
  effectiveAccountDisplayName,
  normalizeAccountFailoverProvider,
  useProviderAccountsList,
} from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { useCachedProviders } from "@/lib/queries";
import { shellMetrics } from "@/lib/shell-metrics";

function groupSubscriptions(
  items: ProviderAccountWithStatus[],
  limits: RateLimitWindow[],
  activeId: string | null | undefined,
  now: number,
) {
  const services = new Map<string, Service>();
  for (const { account, status } of items) {
    const provider = normalizeAccountFailoverProvider(account.providerKind);
    const service: Service = services.get(provider) ?? { provider, accounts: [] };
    services.set(provider, service);
    const signedOut =
      status.authState === "needs_login" ||
      status.authState === "not_connected" ||
      (!!status.loginExpiresAt && Date.parse(status.loginExpiresAt) <= now);
    const latest = new Map<string, RateLimitWindow>();
    const remember = (w: RateLimitWindow) => {
      if (normalizeAccountFailoverProvider(w.provider) !== provider) return;
      const prev = latest.get(w.windowId);
      if (!prev || Date.parse(w.observedAt) >= Date.parse(prev.observedAt))
        latest.set(w.windowId, w);
    };
    if (!signedOut) {
      for (const w of status.quotaSnapshot.windows)
        if (!w.accountId || w.accountId === account.id) remember(w);
      for (const w of limits) if (w.accountId === account.id) remember(w);
    }
    const windows = [...latest.values()].filter((w) => currentLimit(w, now));
    const sameProvider = items.filter(
      (entry) => normalizeAccountFailoverProvider(entry.account.providerKind) === provider,
    );
    const row = {
      id: account.id,
      label: effectiveAccountDisplayName({ account, status }, sameProvider),
      active: account.id === activeId,
      signedOut,
      windows,
    };
    if (row.active) service.accounts.unshift(row);
    else service.accounts.push(row);
  }
  return [...services.values()];
}

function entryHasPairedLimiting(entry: Account["entry"]): boolean {
  return (
    entry !== undefined &&
    (entry.limitingWindowId !== undefined ||
      entry.limitingRemainingPercent !== undefined ||
      entry.limitingResetsAt !== undefined)
  );
}

function summary(current: Account, warnPercent: number) {
  const known = current.windows.filter((w) => remainingLimit(w) !== null);
  const entry = current.entry;
  const paired = entryHasPairedLimiting(entry);
  const targetWindowId = entry ? (paired ? entry.limitingWindowId : entry.windowId) : null;
  const primary = entry
    ? known.find((w) => w.windowId === targetWindowId)
    : (known.find((w) => isFiveHourWindow(w.windowId)) ?? known[0]);
  const rawLeft = entry
    ? entry.state === "available"
      ? paired
        ? (entry.limitingRemainingPercent ?? null)
        : entry.remainingPercent
      : null
    : remainingLimit(primary);
  const left = rawLeft === null ? null : Math.max(0, Math.min(100, Math.round(rawLeft)));
  const resetsAt = entry
    ? paired
      ? (entry.limitingResetsAt ?? null)
      : (primary?.resetsAt ?? null)
    : (primary?.resetsAt ?? null);
  const warn =
    left === 0 || primary?.status === "warning" || (left !== null && 100 - left >= warnPercent);
  return { primary, left, warn, windowId: targetWindowId ?? primary?.windowId ?? null, resetsAt };
}

function QuotaRing({ left, warn }: { left: number | null; warn: boolean }) {
  return (
    <svg
      viewBox="0 0 42 42"
      className="absolute size-full -rotate-90"
      fill="none"
      strokeWidth={warn ? 4 : 3}
      aria-hidden="true"
    >
      <circle
        cx="21"
        cy="21"
        r="19"
        stroke={left === 0 ? "var(--needs)" : "var(--line)"}
        strokeDasharray={left === null || left === 0 ? "4 3" : undefined}
      />
      {left !== null && left > 0 && (
        <circle
          cx="21"
          cy="21"
          r="19"
          stroke={warn ? "var(--needs)" : "var(--action)"}
          pathLength="100"
          strokeDasharray={`${left} 100`}
        />
      )}
    </svg>
  );
}

function SubscriptionBundle({
  services,
  warnPercent,
}: {
  services: Service[];
  warnPercent: number;
}) {
  return (
    <>
      {services.slice(0, 3).map(({ provider, accounts }) => {
        const current = accounts[0];
        if (!current) return null;
        const { left, warn } = summary(current, warnPercent);
        return (
          <span key={provider} className="inline-flex items-center gap-[var(--s1_5u)]">
            <ProviderMark
              provider={provider}
              className="size-[calc(var(--sz-icon-md)+var(--s1u)/2)]"
            />
            <span className="relative grid size-[var(--sz-avatar-md)] place-items-center text-[length:var(--t-3xs)] font-semibold tabular-nums">
              <QuotaRing left={left} warn={warn} />
              {current.signedOut ? "!" : left === null ? "–" : `${left}%`}
            </span>
          </span>
        );
      })}
      {services.length > 3 && <span>+{services.length - 3}</span>}
    </>
  );
}

function ServiceButton({
  bundle = false,
  services,
  overflow,
  warnPercent,
}: {
  services: Service[];
  bundle?: boolean;
  overflow: boolean;
  warnPercent: number;
}) {
  const { t, lang } = useI18n();
  const providers = useCachedProviders();
  const [open, setOpen] = useState(false);
  const refresh = useRefreshHostRateLimits();
  const first = services[0];
  const current = first?.accounts[0];
  if (!first || !current) return null;
  const refreshableHosts = refreshableHostServices(services);
  const canRefreshHost = refreshableHosts.length > 0;
  const refreshHostLabel = refreshableHosts
    .map(
      (service) => service.displayName ?? resolveProviderDisplayName(service.provider, providers),
    )
    .join(", ");
  const multiService = services.length > 1;
  const count = services.reduce((sum, g) => sum + g.accounts.length, 0);
  const title = bundle
    ? t("subscriptions.strip")
    : overflow
      ? t("subscriptions.more")
      : (first.displayName ?? resolveProviderDisplayName(first.provider, providers));
  const { primary, left, warn, windowId } = summary(current, warnPercent);
  const periodLabel = primary
    ? quotaPeriod(primary, lang)
    : entryHasPairedLimiting(current.entry) && windowId
      ? quotaWindowPeriod(windowId, lang)
      : null;
  const detail =
    left === null
      ? t(accountStatusKey(current))
      : [periodLabel, t("subscriptions.remaining", { pct: left })].filter(Boolean).join(" ");
  const label = bundle
    ? [
        title,
        ...services.map((s) => {
          const a = s.accounts[0];
          const pct = a ? summary(a, warnPercent).left : null;
          return (
            (s.displayName ?? resolveProviderDisplayName(s.provider, providers)) +
            " " +
            (a?.signedOut
              ? t("subscriptions.login")
              : pct === null
                ? a
                  ? t(accountStatusKey(a))
                  : t("subscriptions.unknown")
                : t("subscriptions.remaining", { pct }))
          );
        }),
      ].join(" · ")
    : overflow
      ? `${title} +${services.length}`
      : [title, current.label, detail, t("subscriptions.accounts", { count })].join(" · ");
  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next && !refresh.isPending) refresh.reset();
      }}
    >
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size={bundle ? "default" : "icon-lg"}
          className={
            bundle
              ? "my-[var(--s1u)] h-auto min-h-[var(--sz-composer-compact-button)] max-w-full flex-wrap gap-[var(--s3u)] rounded-[var(--r-md)] border-0 px-[var(--s2u)] py-[var(--s1u)] hover:bg-[var(--s2)]"
              : "rounded-full pointer-coarse:size-[var(--sz-control-lg)]"
          }
          title={label}
          aria-label={label}
        >
          {bundle ? (
            <SubscriptionBundle services={services} warnPercent={warnPercent} />
          ) : overflow ? (
            `+${services.length}`
          ) : (
            <span
              className="relative grid size-[var(--sz-control-sm)] place-items-center"
              aria-hidden
            >
              <QuotaRing left={left} warn={warn} />
              <ProviderMark provider={first.provider} />
            </span>
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={title}
        side="top"
        align="start"
        collisionPadding={shellMetrics.subscriptions.viewportInset}
        style={{ width: shellMetrics.subscriptions.panelWidth }}
        className="max-w-[var(--radix-popover-content-available-width)] max-h-[var(--radix-popover-content-available-height)] gap-0 overflow-y-auto bg-popover p-0"
      >
        <div className="flex items-center gap-[var(--s2u)] border-b border-line p-[var(--s3u)] pl-[var(--s5u)]">
          {!overflow && <ProviderMark provider={first.provider} className="size-[var(--s6u)]" />}
          <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            <strong>{title}</strong>
            <p className="text-xs text-fg3">{t("subscriptions.accounts", { count })}</p>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon-lg"
            className="pointer-coarse:size-[var(--sz-control-lg)]"
            aria-label={t("reports.close")}
            onClick={() => setOpen(false)}
          >
            <X />
          </Button>
        </div>
        <div className="divide-y divide-line px-[var(--s5u)]">
          {services.map(({ provider, accounts, displayName }) => (
            <section key={provider} className="py-[var(--s3u)]">
              {overflow && (
                <strong>{displayName ?? resolveProviderDisplayName(provider, providers)}</strong>
              )}
              <div className="divide-y divide-dashed divide-line">
                {accounts.map((a) => (
                  <div
                    key={a.id}
                    className="space-y-[var(--s2u)] py-[var(--s2u)] text-xs [overflow-wrap:anywhere]"
                  >
                    <strong>{a.label}</strong>
                    {a.active && (
                      <span className="ml-[var(--s2u)] text-fg3">{t("subscriptions.active")}</span>
                    )}
                    {!a.windows.length ? (
                      (() => {
                        const rowSummary = summary(a, warnPercent);
                        const paired = entryHasPairedLimiting(a.entry);
                        if (a.entry?.state === "available" && rowSummary.left !== null) {
                          const periodLabel = rowSummary.windowId
                            ? quotaWindowPeriod(rowSummary.windowId, lang)
                            : null;
                          return (
                            <div className="space-y-[var(--s1u)] text-fg3">
                              <p>
                                {[
                                  periodLabel,
                                  t("subscriptions.remaining", { pct: rowSummary.left }),
                                ]
                                  .filter(Boolean)
                                  .join(" · ")}
                              </p>
                              {paired && rowSummary.resetsAt && (
                                <div>
                                  {t("subscriptions.reset", {
                                    time: new Date(rowSummary.resetsAt).toLocaleString(lang, {
                                      month: "numeric",
                                      day: "numeric",
                                      hour: "2-digit",
                                      minute: "2-digit",
                                    }),
                                  })}
                                </div>
                              )}
                            </div>
                          );
                        }
                        return <p className="text-fg3">{t(accountStatusKey(a))}</p>;
                      })()
                    ) : (
                      <div
                        style={{
                          gridTemplateColumns: `repeat(auto-fit,minmax(min(${shellMetrics.subscriptions.windowMinWidth}px,100%),1fr))`,
                        }}
                        className="grid gap-x-[var(--s4u)] gap-y-[var(--s2u)]"
                      >
                        {a.windows.map((w) => {
                          const pct = remainingLimit(w);
                          const period = quotaPeriod(w, lang);
                          return (
                            <div key={w.windowId} className="space-y-[var(--s1u)]">
                              <div className="flex flex-wrap justify-between gap-[var(--s1u)]">
                                <span>{period}</span>
                                <b>
                                  {pct === null
                                    ? w.status === "limited" || w.status === "restricted"
                                      ? t("subscriptions.limited")
                                      : t("subscriptions.unknown")
                                    : t("subscriptions.remaining", { pct })}
                                </b>
                              </div>
                              {pct !== null && (
                                <Meter
                                  value={pct}
                                  tone={
                                    w.status === "warning" || 100 - pct >= warnPercent
                                      ? "needs"
                                      : "running"
                                  }
                                  aria-label={`${a.label} · ${period}`}
                                />
                              )}
                              {w.resetsAt && (
                                <div className="text-fg3">
                                  {t("subscriptions.reset", {
                                    time: new Date(w.resetsAt).toLocaleString(lang, {
                                      month: "numeric",
                                      day: "numeric",
                                      hour: "2-digit",
                                      minute: "2-digit",
                                    }),
                                  })}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                ))}
              </div>
            </section>
          ))}
        </div>
        <div className="grid border-t border-line px-[var(--s2u)] py-[var(--s1u)]">
          {canRefreshHost && (
            <>
              <Button
                type="button"
                variant="ghost"
                className="justify-between pointer-coarse:min-h-[var(--sz-control-lg)]"
                disabled={refresh.isPending}
                onClick={() => {
                  if (!refresh.isPending) refresh.mutate();
                }}
              >
                <span>
                  {refresh.isPending
                    ? multiService
                      ? t("subscriptions.refreshingHost", { host: refreshHostLabel })
                      : t("subscriptions.refreshing")
                    : multiService
                      ? t("subscriptions.refreshHost", { host: refreshHostLabel })
                      : t("subscriptions.refresh")}
                </span>
                <RefreshCw className={refresh.isPending ? "animate-spin" : undefined} />
              </Button>
              {refresh.isError && (
                <p
                  role="alert"
                  className="px-[var(--s3u)] py-[var(--s1u)] text-xs text-[var(--failed)]"
                >
                  {t("subscriptions.refreshFailed")}
                </p>
              )}
            </>
          )}
          <Button
            variant="ghost"
            asChild
            className="justify-between pointer-coarse:min-h-[var(--sz-control-lg)]"
          >
            <Link to="/reports" onClick={() => setOpen(false)}>
              {t("subscriptions.reports")}
              <ChevronRight />
            </Link>
          </Button>
          <Button
            variant="ghost"
            asChild
            className="justify-between pointer-coarse:min-h-[var(--sz-control-lg)]"
          >
            <Link
              to="/settings/$section"
              params={{ section: "providers" }}
              onClick={() => setOpen(false)}
            >
              {t("subscriptions.manage")}
              <ChevronRight />
            </Link>
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}

function SubscriptionRow({
  data,
  bundle,
  items,
  activeId,
}: {
  bundle: boolean;
  data: RateLimitsResponse;
  items: ProviderAccountWithStatus[];
  activeId?: string | null;
}) {
  const { t } = useI18n();
  const now = useNow();
  const services = data.summary
    ? summaryServices(data, activeId, now, t("subscriptions.host"))
    : groupSubscriptions(items, data.windows, activeId, now);
  const [capacity, setCapacity] = useState(Infinity);
  const ref = useRef<HTMLFieldSetElement>(null);
  useLayoutEffect(() => {
    const bar = ref.current;
    if (bundle || !bar || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => {
      const width = bar.querySelector("button")?.offsetWidth;
      const gap = parseFloat(getComputedStyle(bar).columnGap);
      if (entry && width && Number.isFinite(gap))
        setCapacity(Math.max(1, Math.floor((entry.contentRect.width + gap) / (width + gap))));
    });
    observer.observe(bar);
    return () => observer.disconnect();
  }, [bundle]);
  if (services.length > capacity) {
    services.sort(
      (a, b) => Number(Boolean(b.accounts[0]?.active)) - Number(Boolean(a.accounts[0]?.active)),
    );
  }
  const visible = services.length > capacity ? capacity - 1 : services.length;
  const warnPercent = data?.warnPercent ?? 100;
  if (bundle)
    return <ServiceButton bundle services={services} overflow warnPercent={warnPercent} />;
  return (
    <fieldset
      ref={ref}
      aria-label={t("subscriptions.strip")}
      className="mb-[var(--s2u)] flex min-w-0 shrink-0 items-center gap-[var(--s1u)] px-[var(--s4u)]"
    >
      {services.slice(0, visible).map((service) => (
        <ServiceButton
          key={service.provider}
          services={[service]}
          overflow={false}
          warnPercent={warnPercent}
        />
      ))}
      {services.length > visible && (
        <ServiceButton services={services.slice(visible)} overflow warnPercent={warnPercent} />
      )}
    </fieldset>
  );
}

export function SubscriptionStrip({
  activeId,
  bundle = false,
}: {
  activeId?: string | null;
  bundle?: boolean;
}) {
  const limits = useRateLimits();
  const fallback = useProviderAccountsList({ enabled: !!limits.data && !limits.data.summary });
  const { t } = useI18n();
  if (!limits.data?.summary && fallback.data?.isBOff) return null;
  if (
    (!limits.data && limits.isError) ||
    (!limits.data?.summary && !fallback.data && fallback.isError)
  ) {
    return (
      <Link className="text-xs text-fg3" to="/reports">
        {t("subscriptions.failed")}
      </Link>
    );
  }
  if (!limits.data) return null;
  if (limits.data.summary) {
    return limits.data.summary.entries.length ? (
      <SubscriptionRow bundle={bundle} data={limits.data} items={[]} activeId={activeId} />
    ) : null;
  }
  const data = fallback.data;
  if (!data) return null;
  const items = data.accounts.filter(
    ({ account, status }) =>
      account.enabled &&
      !account.archivedAt &&
      account.authMode === "subscription_cli" &&
      account.id === status.accountId,
  );
  items.sort((a, b) => a.account.priority - b.account.priority);
  return items.length ? (
    <SubscriptionRow bundle={bundle} data={limits.data} items={items} activeId={activeId} />
  ) : null;
}
