import type {
  ProviderAccountWithStatus,
  RateLimitsResponse,
  RateLimitWindow,
} from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ChevronRight, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { Meter } from "@/components/ui/card";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useRateLimits } from "@/components/usage/api";
import {
  currentLimit,
  isFiveHourWindow,
  PROVIDER_NAMES,
  quotaPeriod,
  remainingLimit,
} from "@/components/usage/format";
import {
  effectiveAccountDisplayName,
  normalizeAccountFailoverProvider,
  useProviderAccountsList,
} from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { shellMetrics } from "@/lib/shell-metrics";

type Entry = NonNullable<RateLimitsResponse["summary"]>["entries"][number];

type Account = {
  entry?: Entry;
  id: string;
  label: string;
  active: boolean;
  signedOut: boolean;
  windows: RateLimitWindow[];
};

type Service = { displayName?: string; provider: string; accounts: Account[] };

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

function summaryServices(
  data: RateLimitsResponse,
  activeId: string | null | undefined,
  now: number,
  hostLabel: string,
) {
  const services = new Map<string, Service>();
  for (const entry of data.summary?.entries ?? []) {
    const { provider, accountId, displayName } = entry;
    const service: Service = services.get(provider) ?? { provider, displayName, accounts: [] };
    const expired = entry.resetsAt !== null && !(Date.parse(entry.resetsAt) > now);
    const windows =
      entry.state === "available" && !expired
        ? data.windows.filter(
            (w) => w.provider === provider && w.accountId === accountId && currentLimit(w, now),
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

function statusKey(account: Account) {
  if (account.signedOut) return "subscriptions.login";
  switch (account.entry?.state) {
    case "unmetered":
      return "subscriptions.unmetered";
    case "expired":
    case "stale":
      return "subscriptions.stale";
    default:
      return "subscriptions.unknown";
  }
}

function summary(current: Account, warnPercent: number) {
  const known = current.windows.filter((w) => remainingLimit(w) !== null);
  const primary = current.entry
    ? known.find((w) => w.windowId === current.entry?.windowId)
    : (known.find((w) => isFiveHourWindow(w.windowId)) ?? known[0]);
  const left = current.entry
    ? current.entry.state === "available"
      ? current.entry.remainingPercent
      : null
    : remainingLimit(primary);
  const warn =
    left === 0 || primary?.status === "warning" || (left !== null && 100 - left >= warnPercent);
  return { primary, left, warn };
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
  const [open, setOpen] = useState(false);
  const first = services[0];
  const current = first?.accounts[0];
  if (!first || !current) return null;
  const count = services.reduce((sum, g) => sum + g.accounts.length, 0);
  const title = bundle
    ? t("subscriptions.strip")
    : overflow
      ? t("subscriptions.more")
      : (first.displayName ?? PROVIDER_NAMES[first.provider] ?? first.provider);
  const { primary, left, warn } = summary(current, warnPercent);
  const detail =
    left === null
      ? t(statusKey(current))
      : [primary && quotaPeriod(primary, lang), t("subscriptions.remaining", { pct: left })]
          .filter(Boolean)
          .join(" ");
  const label = bundle
    ? [
        title,
        ...services.map((s) => {
          const a = s.accounts[0];
          const pct = a ? summary(a, warnPercent).left : null;
          return (
            (s.displayName ?? PROVIDER_NAMES[s.provider] ?? s.provider) +
            " " +
            (a?.signedOut
              ? t("subscriptions.login")
              : pct === null
                ? a
                  ? t(statusKey(a))
                  : t("subscriptions.unknown")
                : t("subscriptions.remaining", { pct }))
          );
        }),
      ].join(" · ")
    : overflow
      ? `${title} +${services.length}`
      : [title, current.label, detail, t("subscriptions.accounts", { count })].join(" · ");
  return (
    <Popover open={open} onOpenChange={setOpen}>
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
        className="max-w-[var(--radix-popover-content-available-width)] max-h-[var(--radix-popover-content-available-height)] gap-0 overflow-y-auto bg-s1 p-0"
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
              {overflow && <strong>{displayName ?? PROVIDER_NAMES[provider] ?? provider}</strong>}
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
                      <p className="text-fg3">
                        {a.entry?.state === "available" && a.entry.remainingPercent !== null
                          ? t("subscriptions.remaining", { pct: a.entry.remainingPercent })
                          : t(statusKey(a))}
                      </p>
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
                                    ? t("subscriptions.unknown")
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
  if (limits.isError || (!limits.data?.summary && fallback.isError)) {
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
