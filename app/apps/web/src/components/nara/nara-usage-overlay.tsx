import type { UiLanguage, UsageReport } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouterState } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowLeft,
  BarChart3,
  Check,
  ChevronDown,
  ChevronRight,
  Laptop,
  Loader2,
  RefreshCw,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { useCallback, useId, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { ProviderMark } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { useRateLimits, useRefreshHostRateLimits, useUsageReport } from "@/components/usage/api";
import {
  isApiEquivalent,
  localToday,
  localTzOffsetMinutes,
  money,
  resetCountdown,
} from "@/components/usage/format";
import { useClient } from "@/lib/api";
import { probeHostHealth } from "@/lib/host-connection";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useCachedProviders } from "@/lib/queries";
import { isMacPlatform } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";
import { useNaraSheetGuard } from "./nara-sheet";
import {
  buildUsageProviderOptions,
  collectStaleUsageTargets,
  computeEarliestCooldownSeconds,
  computeProviderReportGroups,
  computeTokenBreakdown,
  formatCompactTokens,
  formatShortClock,
  formatUsageRangeDates,
  groupUsageLimitProviders,
  isAllUsageUnpriced,
  type MultiHostLimitsInput,
  resolveTotalsTokens,
  type UsageAccountGroupView,
  type UsageHostOption,
  type UsageLimitRowView,
  type UsageOverlayRange,
  type UsageOverlayTab,
  type UsageProviderDescriptor,
  type UsageProviderGroupView,
} from "./usage-overlay-model";

const HATCHED_BAR_BG =
  "repeating-linear-gradient(-45deg, var(--edge) 0 1.5px, transparent 1.5px 5px), var(--s2)";

const TABS_LABEL: Record<UsageOverlayTab, { ko: string; en: string }> = {
  limits: { ko: "한도", en: "Limits" },
  cost: { ko: "비용", en: "Cost" },
  tokens: { ko: "토큰", en: "Tokens" },
};

const RANGES: readonly { id: UsageOverlayRange; ko: string; en: string }[] = [
  { id: "day", ko: "오늘", en: "Today" },
  { id: "week", ko: "이번 주", en: "Week" },
  { id: "month", ko: "이번 달", en: "Month" },
];

const SHORT_LANDSCAPE_QUERY = "(max-height: 479.98px)";

function readShortLandscape(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia(SHORT_LANDSCAPE_QUERY).matches;
}

function subscribeShortLandscape(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => {};
  const list = window.matchMedia(SHORT_LANDSCAPE_QUERY);
  list.addEventListener?.("change", onChange);
  return () => list.removeEventListener?.("change", onChange);
}

function useShortLandscape(): boolean {
  return useSyncExternalStore(subscribeShortLandscape, readShortLandscape, () => false);
}

function LimitBar({
  label,
  remainingPercent,
  remainingTimePercent,
  isExhausted,
  tall = false,
  lang,
}: {
  label: string;
  remainingPercent: number | null;
  remainingTimePercent: number | null;
  isExhausted: boolean;
  tall?: boolean;
  lang: UiLanguage;
}) {
  if (remainingPercent === null) return null;
  const ariaLabel =
    lang === "ko"
      ? `${label} 한도는 ${remainingPercent}%${remainingTimePercent !== null ? `, 시간은 ${Math.round(remainingTimePercent)}%` : ""} 남음`
      : `${label}: ${remainingPercent}% left${remainingTimePercent !== null ? `, ${Math.round(remainingTimePercent)}% time remaining` : ""}`;
  return (
    <div className="relative py-1" role="img" aria-label={ariaLabel} data-testid="usage-limit-bar">
      <div
        className={cn(
          "overflow-hidden rounded-[var(--r-pill)]",
          tall ? "h-2" : "h-1.5",
          isExhausted
            ? "bg-[color-mix(in_srgb,var(--failed)_22%,var(--s2))]"
            : !tall
              ? "bg-[var(--s3)]"
              : "",
        )}
        style={!isExhausted && tall ? { background: HATCHED_BAR_BG } : undefined}
      >
        <div
          className={cn(
            "h-full rounded-[var(--r-pill)]",
            isExhausted ? "bg-[var(--failed)]" : "bg-[var(--fg2)]",
          )}
          style={{ width: `${Math.max(0, Math.min(100, remainingPercent))}%` }}
        />
      </div>
      {remainingTimePercent !== null && (
        <span
          aria-hidden="true"
          data-testid="usage-pace-tick"
          className={cn(
            "pointer-events-none absolute top-0 -ml-[var(--border-hairline)] w-0.5 rounded-[var(--r-xs)] bg-[var(--fg)] shadow-[0_0_0_2px_var(--lift)]",
            tall ? "h-4" : "h-3.5",
          )}
          style={{ left: `${Math.max(0, Math.min(100, remainingTimePercent))}%` }}
        />
      )}
    </div>
  );
}

function LowWarningBadge({ lang }: { lang: UiLanguage }) {
  return (
    <span
      data-testid="usage-low-badge"
      className="inline-flex shrink-0 items-center gap-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]"
    >
      <AlertTriangle className="size-3.5" aria-hidden="true" />
      <span>{lang === "ko" ? "곧 차요" : "Low"}</span>
    </span>
  );
}

function LimitRowCard({
  row,
  measuredAtLabel,
  mobile,
  nowMs,
  lang,
}: {
  row: UsageLimitRowView;
  measuredAtLabel: string;
  mobile: boolean;
  nowMs: number;
  lang: UiLanguage;
}) {
  const remainingText =
    row.remainingPercent === null
      ? (row.statusLabel ?? (lang === "ko" ? "아직 몰라요" : "Unknown"))
      : lang === "ko"
        ? `${row.remainingPercent}% 남음`
        : `${row.remainingPercent}% left`;
  const resetText =
    row.resetsAt === null
      ? null
      : Date.parse(row.resetsAt) <= nowMs
        ? lang === "ko"
          ? "초기화 대기 중"
          : "Reset due"
        : lang === "ko"
          ? `${resetCountdown(row.resetsAt, lang, nowMs)} 뒤 초기화`
          : `Resets in ${resetCountdown(row.resetsAt, lang, nowMs)}`;

  if (mobile) {
    return (
      <div className="min-w-0" data-testid="usage-limit-row" data-window-id={row.windowId}>
        <div className="flex items-center gap-2 text-[length:var(--t-ui)]">
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)] [overflow-wrap:anywhere]">
            {row.label}
          </span>
          {row.isLow && <LowWarningBadge lang={lang} />}
          <strong
            className={cn(
              "shrink-0 font-semibold tabular-nums",
              row.isExhausted ? "text-[var(--failed)]" : "text-[var(--fg)]",
            )}
          >
            {remainingText}
          </strong>
        </div>
        <LimitBar
          label={row.label}
          remainingPercent={row.remainingPercent}
          remainingTimePercent={row.remainingTimePercent}
          isExhausted={row.isExhausted}
          tall
          lang={lang}
        />
        {(resetText || row.paceLabel) && (
          <div className="flex items-center justify-between gap-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {resetText && (
              <span className="tabular-nums" data-testid="usage-reset-badge">
                {resetText}
              </span>
            )}
            {row.paceLabel && (
              <span className="ml-auto shrink-0" data-testid="usage-pace-label">
                {row.paceLabel}
              </span>
            )}
          </div>
        )}
      </div>
    );
  }

  return (
    <div
      data-testid="usage-limit-card"
      data-window-id={row.windowId}
      className="min-w-0 rounded-[var(--r-lg)] bg-[var(--lift)] px-4 pt-3 pb-4"
    >
      <div className="flex items-baseline justify-between gap-3 text-[length:var(--t-2xs)] text-[var(--fg2)]">
        <span className="min-w-0 font-medium [overflow-wrap:anywhere]">{row.label}</span>
        {measuredAtLabel && (
          <time className="shrink-0 text-[var(--fg3)] tabular-nums">{measuredAtLabel}</time>
        )}
      </div>
      <div className="mt-1 mb-2 flex flex-wrap items-center gap-x-2 gap-y-1">
        <strong
          className={cn(
            "text-[length:var(--t-hero)] font-semibold leading-[1.35] tracking-[-0.02em] tabular-nums",
            row.isExhausted ? "text-[var(--failed)]" : "text-[var(--fg)]",
          )}
        >
          {remainingText}
        </strong>
        {row.isLow && <LowWarningBadge lang={lang} />}
        {resetText && (
          <span
            data-testid="usage-reset-badge"
            className="ml-auto rounded-[var(--r-sm)] bg-[var(--bg)] px-2 text-[length:var(--t-2xs)] leading-6 whitespace-nowrap text-[var(--fg2)] tabular-nums dark:bg-[var(--sunk)]"
          >
            {resetText}
          </span>
        )}
      </div>
      <LimitBar
        label={row.label}
        remainingPercent={row.remainingPercent}
        remainingTimePercent={row.remainingTimePercent}
        isExhausted={row.isExhausted}
        lang={lang}
      />
    </div>
  );
}

function ProviderLimitGroup({
  group,
  hostFiltered,
  mobile,
  expandedKeys,
  onToggleAccount,
  nowMs,
  lang,
}: {
  group: UsageProviderGroupView;
  hostFiltered: boolean;
  mobile: boolean;
  expandedKeys: ReadonlySet<string>;
  onToggleAccount: (key: string) => void;
  nowMs: number;
  lang: UiLanguage;
}) {
  const renderAccountSubtitle = (account: UsageAccountGroupView, includeTime: boolean) => {
    const parts: string[] = [];
    if (!hostFiltered && account.hostName) parts.push(account.hostName);
    if (account.stale && !account.billingInactive) {
      parts.push(lang === "ko" ? "새로고침 대기" : "Stale");
    }
    if (includeTime && !account.billingInactive && account.measuredAt) {
      const clock = formatShortClock(account.measuredAt, lang);
      if (clock) parts.push(clock);
    }
    return parts.join(" · ");
  };

  return (
    <section
      data-testid="usage-provider-group"
      data-provider={group.provider}
      className={cn(mobile ? "rounded-[var(--r-xl)] bg-[var(--lift)] px-4 pt-4 pb-5" : "space-y-2")}
    >
      <h3 className="flex items-center gap-2 text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
        <ProviderMark provider={group.provider} className="size-5" />
        <span className="min-w-0 [overflow-wrap:anywhere]">{group.displayName}</span>
      </h3>

      {group.accounts.length === 0 ? (
        <p className="mt-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {group.unmeteredReason ??
            (lang === "ko" ? "표시할 계정이 없어요." : "No accounts to display.")}
        </p>
      ) : (
        group.accounts.map((account, index) => {
          const isFirst = index === 0;
          const isExpanded = expandedKeys.has(account.key);
          const measuredClock = formatShortClock(account.measuredAt, lang);
          const subtitle = renderAccountSubtitle(account, mobile && (isFirst || isExpanded));

          if (account.billingInactive) {
            return (
              <div
                key={account.key}
                data-testid="usage-account-inactive"
                className="mt-2 flex items-center justify-between gap-3 rounded-[var(--r-md)] px-2 py-2"
              >
                <div className="min-w-0">
                  <div className="text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                    {account.accountLabel}
                  </div>
                  {subtitle && (
                    <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">{subtitle}</div>
                  )}
                </div>
                <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-2 text-[length:var(--t-2xs)] leading-[var(--lh-body)] text-[var(--fg2)]">
                  {lang === "ko" ? "결제 중단" : "Billing paused"}
                </span>
              </div>
            );
          }

          const cardsGrid =
            account.windows.length === 0 ? (
              <p
                data-testid="usage-account-unavailable"
                className={cn(
                  "text-[length:var(--t-2xs)] text-[var(--fg3)]",
                  mobile ? "mt-2" : "mt-1 px-1",
                )}
              >
                {account.unavailableReason ??
                  account.statusLabel ??
                  (lang === "ko" ? "아직 몰라요" : "Unknown")}
              </p>
            ) : (
              <>
                {account.needsLogin && (
                  <p
                    data-testid="usage-account-login-prompt"
                    className={cn(
                      "text-[length:var(--t-2xs)] font-medium text-[var(--failed)]",
                      mobile ? "mt-2" : "mt-1 px-1",
                    )}
                  >
                    {lang === "ko"
                      ? "로그인이 필요해요. 다시 로그인하면 최신 한도를 보여 줘요."
                      : "Sign in required. Sign in again to refresh these limits."}
                  </p>
                )}
                <div
                  className={cn(
                    "grid grid-cols-[repeat(auto-fit,minmax(min(100%,280px),1fr))]",
                    mobile ? "mt-3 gap-x-6 gap-y-4" : "mt-1 gap-2",
                  )}
                >
                  {account.windows.map((row) => (
                    <LimitRowCard
                      key={row.key}
                      row={row}
                      measuredAtLabel={measuredClock}
                      mobile={mobile}
                      nowMs={nowMs}
                      lang={lang}
                    />
                  ))}
                </div>
              </>
            );

          if (isFirst) {
            return (
              <div key={account.key} data-testid="usage-account-primary">
                {mobile ? (
                  <p className="mt-1 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                    {[account.accountLabel, subtitle].filter(Boolean).join(" · ")}
                  </p>
                ) : (
                  <div className="mt-1 flex items-center gap-2 px-1 py-1">
                    <span className="text-[length:var(--t-ui)] font-medium text-[var(--fg2)]">
                      {account.accountLabel}
                    </span>
                    {subtitle && (
                      <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {subtitle}
                      </span>
                    )}
                  </div>
                )}
                {cardsGrid}
              </div>
            );
          }

          const collapsedLabel =
            account.statusLabel ??
            (account.lowestRemainingPercent !== null
              ? lang === "ko"
                ? `${account.lowestRemainingPercent}% 남음`
                : `${account.lowestRemainingPercent}% left`
              : lang === "ko"
                ? "아직 몰라요"
                : "Unknown");
          const showLowBadge =
            account.statusLabel === null &&
            account.lowestRemainingPercent !== null &&
            account.isLowestLow;

          return (
            <div key={account.key} className="mt-2" data-testid="usage-account-accordion">
              <button
                type="button"
                aria-expanded={isExpanded}
                data-testid="usage-account-accordion-toggle"
                onClick={() => onToggleAccount(account.key)}
                className="nara-focus-inset flex min-h-10 w-full items-center gap-3 rounded-[var(--r-md)] px-2 py-1.5 text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:min-h-12"
              >
                <span className="min-w-0 flex-1">
                  <b className="block font-medium text-[var(--fg)] [overflow-wrap:anywhere]">
                    {account.accountLabel}
                  </b>
                  {subtitle && (
                    <small className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {subtitle}
                    </small>
                  )}
                </span>
                {!isExpanded && collapsedLabel && (
                  <span className="flex shrink-0 items-center gap-2">
                    {showLowBadge && <LowWarningBadge lang={lang} />}
                    <span
                      data-testid="usage-account-collapsed-status"
                      className={cn(
                        "text-[length:var(--t-2xs)] font-medium tabular-nums",
                        account.statusCritical ? "text-[var(--failed)]" : "text-[var(--fg3)]",
                      )}
                    >
                      {collapsedLabel}
                    </span>
                  </span>
                )}
                <ChevronDown
                  className={cn(
                    "size-4 shrink-0 text-[var(--fg4)] transition-transform duration-[var(--dur-1)]",
                    isExpanded && "rotate-180",
                  )}
                  aria-hidden="true"
                />
              </button>
              {isExpanded && cardsGrid}
            </div>
          );
        })
      )}
    </section>
  );
}

function FilterMenu({
  label,
  value,
  options,
  open,
  onToggle,
  onSelect,
  testId,
  align,
  mobile,
}: {
  label: string;
  value: string;
  options: readonly { id: string; name: string; icon?: React.ReactNode }[];
  open: boolean;
  onToggle: () => void;
  onSelect: (id: string) => void;
  testId: string;
  align: "host" | "provider";
  mobile: boolean;
}) {
  const current = options.find((o) => o.id === value) ?? options[0];
  return (
    <div className={cn("relative min-w-0", mobile ? "flex-1" : "flex-none")}>
      <button
        type="button"
        data-testid={testId}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`${label}, ${current?.name ?? ""}`}
        onClick={onToggle}
        className={cn(
          "nara-focus-inset flex w-full items-center gap-1 rounded-[var(--r-md)] bg-[var(--lift)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)] aria-expanded:bg-[var(--s2)] aria-expanded:text-[var(--fg)]",
          mobile ? "min-h-11 max-w-none" : "min-h-9 max-w-[160px]",
        )}
      >
        <span className="min-w-0 flex-1 truncate text-left" title={current?.name}>
          {current?.name}
        </span>
        <ChevronDown className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
      </button>
      {open && (
        <div
          role="menu"
          data-testid={`${testId}-menu`}
          className={cn(
            "nara-usage-filter-menu absolute top-[calc(100%+4px)] z-20 w-60 max-w-[80vw] rounded-[var(--r-lg)] bg-[var(--card)] p-1 shadow-[var(--lift-2)]",
            mobile && align === "host" ? "right-auto left-0" : "right-0 left-auto",
          )}
        >
          {options.map((opt) => {
            const selected = opt.id === value;
            return (
              <button
                key={opt.id || "__all"}
                type="button"
                role="menuitemradio"
                aria-checked={selected}
                onClick={() => onSelect(opt.id)}
                className={cn(
                  "nara-focus-inset flex w-full items-center gap-2 rounded-[var(--r-md)] px-2.5 text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                  mobile ? "min-h-11" : "min-h-9",
                  selected && "bg-[var(--sel)] font-medium text-[var(--fg)]",
                )}
              >
                <span className="grid size-4 shrink-0 place-items-center text-[var(--fg3)]">
                  {opt.icon}
                </span>
                <span className="min-w-0 flex-1 truncate">{opt.name}</span>
                {selected && (
                  <Check className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

function DailyMiniBars({
  report,
  mode,
  lang,
}: {
  report: UsageReport;
  mode: "cost" | "tokens";
  lang: UiLanguage;
}) {
  const days = report.days;
  if (days.length <= 1) return null;
  const values = days.map((_, i) =>
    (report.series.provider ?? []).reduce(
      (sum, s) => sum + (mode === "tokens" ? (s.dailyTokens[i] ?? 0) : (s.dailyCostUsd[i] ?? 0)),
      0,
    ),
  );
  const maxVal = Math.max(0, ...values);
  if (maxVal <= 0) return null;
  const peakIdx = values.indexOf(maxVal);
  const peakDay = days[peakIdx] ?? "";
  const formatVal = (v: number) =>
    mode === "tokens" ? formatCompactTokens(v, lang) : money(v, false);
  const firstDay = days[0] ?? "";
  const lastDay = days[days.length - 1] ?? "";
  return (
    <div className="mb-5" data-testid="usage-daily-bars">
      <div
        className="flex h-[72px] items-end gap-[var(--s1u)]"
        role="img"
        aria-label={days.map((d, i) => `${d} ${formatVal(values[i] ?? 0)}`).join(", ")}
      >
        {days.map((d, i) => {
          const val = values[i] ?? 0;
          const pct = maxVal > 0 ? (val / maxVal) * 100 : 0;
          return (
            <span
              key={d}
              title={`${d} · ${formatVal(val)}`}
              className="group flex h-full flex-1 items-end justify-center"
            >
              <i
                className="block min-h-[2px] w-full max-w-10 rounded-t-[var(--r-xs)] bg-[var(--fg4)] transition-colors group-hover:bg-[var(--fg)]"
                style={{ height: `${pct}%` }}
              />
            </span>
          );
        })}
      </div>
      <div className="mt-1 flex justify-between text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
        <span>{firstDay}</span>
        <span>{lastDay}</span>
      </div>
      <p className="mt-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
        {lang === "ko"
          ? `가장 많은 날은 ${peakDay}, ${formatVal(maxVal)}이에요.`
          : `Peak day: ${peakDay} (${formatVal(maxVal)}).`}
      </p>
    </div>
  );
}

export interface NaraUsageOverlayProps {
  open: boolean;
  onClose: () => void;
  limitsInputs: readonly MultiHostLimitsInput[];
  limitsLoading?: boolean;
  limitsError?: boolean;
  staleErrorTargets?: readonly string[];
  onRefreshLimits?: () => void;
  refreshing?: boolean;
  refreshNotice?: string | null;
  hosts: readonly UsageHostOption[];
  providerDescriptors?: readonly UsageProviderDescriptor[];
  report?: UsageReport;
  reportLoading?: boolean;
  reportError?: boolean;
  tab: UsageOverlayTab;
  onTabChange: (tab: UsageOverlayTab) => void;
  range: UsageOverlayRange;
  onRangeChange: (range: UsageOverlayRange) => void;
  hostFilter: string;
  onHostFilterChange: (hostId: string) => void;
  providerFilter: string;
  onProviderFilterChange: (providerId: string) => void;
  activeAccountId?: string | null;
  offline?: boolean;
  connectionLost?: boolean;
  hasShellConnectionBanner?: boolean;
  onRetryConnection?: () => void;
  retryingConnection?: boolean;
  lastSyncedAt?: string | null;
  isMobile?: boolean;
  isLandscape?: boolean;
  lang?: UiLanguage;
  nowMs?: number;
  onNavigate?: (path: string) => void;
}

export function NaraUsageOverlay({
  open,
  onClose,
  limitsInputs,
  limitsLoading = false,
  limitsError = false,
  staleErrorTargets = [],
  onRefreshLimits,
  refreshing = false,
  refreshNotice = null,
  hosts,
  providerDescriptors = [],
  report,
  reportLoading = false,
  reportError = false,
  tab,
  onTabChange,
  range,
  onRangeChange,
  hostFilter,
  onHostFilterChange,
  providerFilter,
  onProviderFilterChange,
  activeAccountId,
  offline = false,
  connectionLost = false,
  hasShellConnectionBanner = false,
  onRetryConnection,
  retryingConnection = false,
  lastSyncedAt = null,
  isMobile = false,
  isLandscape = false,
  lang = "ko",
  nowMs,
  onNavigate,
}: NaraUsageOverlayProps) {
  const id = useId();
  const { blocked, bindRef } = useNaraSheetGuard(open, id);
  const [openMenu, setOpenMenu] = useState<"host" | "provider" | null>(null);
  const [mobileFiltersOpen, setMobileFiltersOpen] = useState(false);
  const [expandedKeys, setExpandedKeys] = useState<Set<string>>(() => new Set());
  const clockNow = useNow();
  const effectiveNow = nowMs ?? clockNow;
  const openMenuRef = useRef(openMenu);
  openMenuRef.current = openMenu;
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const bindDialogRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      const previous =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      const releaseGuard = bindRef(node);
      const firstFocusable = node.querySelector<HTMLElement>(
        'button:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
      );
      (firstFocusable ?? node).focus();
      const onKeyDown = (event: KeyboardEvent) => {
        if (isImeComposingEvent(event)) return;
        if (event.key === "Escape") {
          event.stopPropagation();
          if (openMenuRef.current !== null) {
            setOpenMenu(null);
          } else {
            onCloseRef.current();
          }
        }
      };
      window.addEventListener("keydown", onKeyDown);
      return () => {
        window.removeEventListener("keydown", onKeyDown);
        setOpenMenu(null);
        setMobileFiltersOpen(false);
        releaseGuard?.();
        if (previous?.isConnected) previous.focus();
      };
    },
    [bindRef],
  );

  const groups = useMemo(
    () =>
      groupUsageLimitProviders(limitsInputs, {
        hostFilter,
        providerFilter,
        activeAccountId,
        providers: providerDescriptors,
        nowMs: effectiveNow,
        lang,
      }),
    [
      limitsInputs,
      hostFilter,
      providerFilter,
      activeAccountId,
      providerDescriptors,
      effectiveNow,
      lang,
    ],
  );

  const providerOptions = useMemo(
    () => buildUsageProviderOptions(limitsInputs, report, providerDescriptors),
    [limitsInputs, report, providerDescriptors],
  );

  const disconnected = offline || connectionLost;
  const showConnectionNotice = hasShellConnectionBanner ? false : disconnected;
  const suppressStaleForConnection = disconnected;
  const staleTargets = useMemo(
    () => collectStaleUsageTargets(groups, suppressStaleForConnection, staleErrorTargets),
    [groups, suppressStaleForConnection, staleErrorTargets],
  );

  const hasPaceTick = useMemo(
    () =>
      groups.some((g) =>
        g.accounts.some((a) => a.windows.some((w) => w.remainingTimePercent !== null)),
      ),
    [groups],
  );

  if (!open || blocked) return null;

  const hostOptions = [
    { id: "", name: lang === "ko" ? "전체 컴퓨터" : "All hosts" },
    ...hosts.map((h) => ({
      id: h.id,
      name: h.name,
      icon: <Laptop className="size-4" aria-hidden="true" />,
    })),
  ];

  const aiOptions = [
    { id: "", name: lang === "ko" ? "전체 AI" : "All AI" },
    ...providerOptions.map((p) => ({
      id: p.id,
      name: p.displayName ?? p.id,
      icon: <ProviderMark provider={p.id} className="size-4" />,
    })),
  ];

  const activeHostLabel =
    hostOptions.find((h) => h.id === hostFilter)?.name ?? hostOptions[0]?.name ?? "";
  const activeAiLabel =
    aiOptions.find((p) => p.id === providerFilter)?.name ?? aiOptions[0]?.name ?? "";
  const hasFilter = Boolean(hostFilter || providerFilter);

  const toggleAccount = (key: string) => {
    setExpandedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const tabClass = (active: boolean) =>
    cn(
      "nara-focus-inset flex-1 px-3 text-[length:var(--t-2xs)] font-medium whitespace-nowrap transition-colors",
      isMobile ? "min-h-11 rounded-[var(--r-pill)]" : "min-h-7 rounded-[var(--r-sm)]",
      active
        ? "bg-[var(--card)] text-[var(--fg)] shadow-[var(--lift-1)] dark:bg-[var(--s3)] dark:shadow-none"
        : "text-[var(--fg3)] hover:text-[var(--fg)]",
    );

  const tabSwitcher = (
    <div
      role="tablist"
      aria-label={lang === "ko" ? "사용량 보기" : "Usage view"}
      className={cn(
        "flex gap-1 rounded-[var(--r-md)] p-1",
        isMobile
          ? "h-[52px] w-full items-center rounded-[var(--r-pill)] bg-[var(--lift)]"
          : "shrink-0 bg-[var(--sunk)]",
      )}
    >
      <button
        type="button"
        role="tab"
        aria-selected={tab === "limits"}
        data-testid="usage-tab-limits"
        onClick={() => onTabChange("limits")}
        className={tabClass(tab === "limits")}
      >
        {lang === "ko" ? TABS_LABEL.limits.ko : TABS_LABEL.limits.en}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={tab === "cost"}
        data-testid="usage-tab-cost"
        onClick={() => onTabChange("cost")}
        className={tabClass(tab === "cost")}
      >
        {lang === "ko" ? TABS_LABEL.cost.ko : TABS_LABEL.cost.en}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={tab === "tokens"}
        data-testid="usage-tab-tokens"
        onClick={() => onTabChange("tokens")}
        className={tabClass(tab === "tokens")}
      >
        {lang === "ko" ? TABS_LABEL.tokens.ko : TABS_LABEL.tokens.en}
      </button>
    </div>
  );

  const filterControls = (
    <>
      <FilterMenu
        label={lang === "ko" ? "컴퓨터 고르기" : "Select host"}
        value={hostFilter}
        options={hostOptions}
        open={openMenu === "host"}
        onToggle={() => setOpenMenu((m) => (m === "host" ? null : "host"))}
        onSelect={(val) => {
          onHostFilterChange(val);
          setOpenMenu(null);
        }}
        testId="usage-filter-host"
        align="host"
        mobile={isMobile}
      />
      <FilterMenu
        label={lang === "ko" ? "AI 고르기" : "Select AI"}
        value={providerFilter}
        options={aiOptions}
        open={openMenu === "provider"}
        onToggle={() => setOpenMenu((m) => (m === "provider" ? null : "provider"))}
        onSelect={(val) => {
          onProviderFilterChange(val);
          setOpenMenu(null);
        }}
        testId="usage-filter-provider"
        align="provider"
        mobile={isMobile}
      />
    </>
  );

  const renderLimitsBody = () => {
    if (limitsLoading && groups.length === 0) {
      return (
        <div className="space-y-3 py-2" aria-busy="true" data-testid="usage-limits-loading">
          <div className="h-24 rounded-[var(--r-lg)] bg-[var(--s2)]" />
          <div className="h-24 rounded-[var(--r-lg)] bg-[var(--s2)]" />
        </div>
      );
    }
    if (limitsError && groups.length === 0) {
      return (
        <div
          data-testid="usage-limits-error"
          className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg2)]"
        >
          <p>{lang === "ko" ? "사용량을 불러오지 못했어요." : "Could not load usage limits."}</p>
          {onRefreshLimits && (
            <button
              type="button"
              disabled={disconnected || refreshing}
              onClick={onRefreshLimits}
              className="nara-focus-inset mt-3 inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] disabled:opacity-40"
            >
              {lang === "ko" ? "다시 불러오기" : "Retry"}
            </button>
          )}
        </div>
      );
    }
    if (groups.length === 0) {
      return (
        <p
          data-testid="usage-limits-empty"
          className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]"
        >
          {hostFilter
            ? lang === "ko"
              ? "이 컴퓨터에는 한도를 볼 계정이 없어요."
              : "No accounts with limits on this host."
            : lang === "ko"
              ? "여기에는 아직 한도를 볼 계정이 없어요."
              : "No accounts with limits yet."}
        </p>
      );
    }

    return (
      <div className={cn(isMobile ? "space-y-3" : "space-y-6")}>
        {groups.map((group) => (
          <ProviderLimitGroup
            key={group.provider}
            group={group}
            hostFiltered={Boolean(hostFilter)}
            mobile={isMobile}
            expandedKeys={expandedKeys}
            onToggleAccount={toggleAccount}
            nowMs={effectiveNow}
            lang={lang}
          />
        ))}
        {hasPaceTick && (
          <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {lang === "ko"
              ? "세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요."
              : "The vertical tick marks remaining time until reset. Bars extending past the tick have headroom."}
          </p>
        )}
        {staleTargets.length > 0 && (
          <div
            role="status"
            data-testid="usage-stale-banner"
            className="flex items-start gap-2 rounded-[var(--r-lg)] bg-[var(--ambs)] px-4 py-3 text-[length:var(--t-2xs)] text-[var(--amb)]"
          >
            <AlertTriangle className="mt-0.5 size-4 shrink-0" aria-hidden="true" />
            <span className="min-w-0 [overflow-wrap:anywhere]">
              {lang === "ko"
                ? `${staleTargets.join(", ")} 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.`
                : `Could not refresh limits for ${staleTargets.join(", ")}. Showing the last known values.`}
            </span>
          </div>
        )}
      </div>
    );
  };

  const renderReportBody = (mode: "cost" | "tokens") => {
    const rangeControls = (
      <div className="flex shrink-0 gap-1 rounded-[var(--r-md)] bg-[var(--sunk)] p-1">
        {RANGES.map((item) => {
          const active = range === item.id;
          return (
            <button
              key={item.id}
              type="button"
              aria-pressed={active}
              data-testid={
                item.id === "day"
                  ? "usage-range-day"
                  : item.id === "week"
                    ? "usage-range-week"
                    : "usage-range-month"
              }
              onClick={() => onRangeChange(item.id)}
              className={cn(
                "nara-focus-inset min-h-7 rounded-[var(--r-sm)] px-3 text-[length:var(--t-2xs)] font-medium whitespace-nowrap max-md:min-h-10",
                active
                  ? "bg-[var(--card)] text-[var(--fg)] shadow-[var(--lift-1)] dark:bg-[var(--s3)] dark:shadow-none"
                  : "text-[var(--fg3)] hover:text-[var(--fg)]",
              )}
            >
              {lang === "ko" ? item.ko : item.en}
            </button>
          );
        })}
      </div>
    );

    if (reportLoading && !report) {
      return (
        <div className="space-y-4">
          {rangeControls}
          <div className="h-24 rounded-[var(--r-lg)] bg-[var(--s2)]" aria-busy="true" />
        </div>
      );
    }

    if (reportError && !report && !disconnected) {
      return (
        <div className="space-y-4">
          {rangeControls}
          <p className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]">
            {lang === "ko" ? "사용 기록을 불러오지 못했어요." : "Could not load usage report."}
          </p>
        </div>
      );
    }

    const providerCards = report
      ? computeProviderReportGroups(report, providerDescriptors, providerFilter, mode)
      : [];

    if (!report || providerCards.length === 0) {
      return (
        <div className="space-y-4">
          {rangeControls}
          <p
            data-testid={`usage-${mode}-empty`}
            className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]"
          >
            {lang === "ko" ? "여기에는 아직 사용 기록이 없어요." : "No usage recorded here yet."}
          </p>
        </div>
      );
    }

    const allUnpriced = mode === "cost" && isAllUsageUnpriced(report.totals);
    const prevAllUnpriced = mode === "cost" && isAllUsageUnpriced(report.previousTotals);
    const isSeriesUnpriced = (entry: {
      costUsd: number;
      estimatedCostUsd: number;
      turns: number;
    }) =>
      mode === "cost" &&
      (allUnpriced ||
        (report.totals.unpricedTurns > 0 &&
          entry.costUsd === 0 &&
          entry.estimatedCostUsd === 0 &&
          entry.turns > 0));
    const unpricedShortLabel = lang === "ko" ? "가격 모름" : "Unpriced";
    const totalCostValue = report.totals.resolvedCostUsd ?? report.totals.costUsd;
    const prevCostValue = report.previousTotals.resolvedCostUsd ?? report.previousTotals.costUsd;
    const totalTokValue = resolveTotalsTokens(report.totals);
    const prevTokValue = resolveTotalsTokens(report.previousTotals);
    const tokenSplit = computeTokenBreakdown(report.totals);
    const prevLabel =
      range === "day"
        ? lang === "ko"
          ? "어제"
          : "Yesterday"
        : range === "week"
          ? lang === "ko"
            ? "지난주"
            : "Previous week"
          : `${report.days[0] ?? ""} – ${report.days[report.days.length - 1] ?? ""}`;

    return (
      <div className="space-y-4" data-testid={`usage-${mode}-panel`}>
        <div
          className={cn(
            "flex gap-3",
            isMobile && !isLandscape
              ? "flex-col items-stretch"
              : "flex-row-reverse items-center justify-between",
          )}
        >
          {rangeControls}
          <div className="flex flex-wrap items-baseline gap-x-3">
            <strong className="text-[length:var(--t-hero)] font-semibold leading-[1.35] tracking-[-0.02em] text-[var(--fg)] tabular-nums">
              {allUnpriced
                ? lang === "ko"
                  ? "가격을 몰라요"
                  : "Unpriced"
                : mode === "tokens"
                  ? formatCompactTokens(totalTokValue, lang)
                  : money(totalCostValue, report.totals.estimatedCostUsd > 0)}
            </strong>
            {!allUnpriced && (
              <span className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                {range === "month"
                  ? prevLabel
                  : `${prevLabel} ${
                      mode === "tokens"
                        ? formatCompactTokens(prevTokValue, lang)
                        : prevAllUnpriced
                          ? unpricedShortLabel
                          : money(prevCostValue, report.previousTotals.estimatedCostUsd > 0)
                    }`}
              </span>
            )}
          </div>
        </div>

        {mode === "tokens" && (
          <dl className="grid grid-cols-3 gap-2 rounded-[var(--r-lg)] bg-[var(--lift)] px-4 py-3 text-[length:var(--t-2xs)]">
            <div>
              <dt className="text-[var(--fg3)]">{lang === "ko" ? "입력" : "Input"}</dt>
              <dd className="font-semibold text-[var(--fg)] tabular-nums">
                {formatCompactTokens(tokenSplit.input, lang)}
              </dd>
            </div>
            <div>
              <dt className="text-[var(--fg3)]">{lang === "ko" ? "출력" : "Output"}</dt>
              <dd className="font-semibold text-[var(--fg)] tabular-nums">
                {formatCompactTokens(tokenSplit.output, lang)}
              </dd>
            </div>
            <div>
              <dt className="text-[var(--fg3)]">{lang === "ko" ? "캐시" : "Cache"}</dt>
              <dd className="font-semibold text-[var(--fg)] tabular-nums">
                {formatCompactTokens(tokenSplit.cache, lang)}
              </dd>
            </div>
          </dl>
        )}

        {!allUnpriced && range !== "day" && (
          <DailyMiniBars report={report} mode={mode} lang={lang} />
        )}

        <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,280px),1fr))] gap-2">
          {providerCards.map((card) => {
            const cardUnpriced = isSeriesUnpriced(card);
            return (
              <div
                key={card.key}
                data-testid="usage-report-provider-card"
                className="min-w-0 rounded-[var(--r-lg)] bg-[var(--lift)] px-4 pt-3 pb-4"
              >
                <div className="flex items-center gap-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                  <ProviderMark provider={card.key} className="size-5" />
                  <span className="truncate">{card.displayName}</span>
                </div>
                <div className="mt-1 mb-2">
                  <strong className="text-[length:var(--t-hero)] font-semibold leading-[1.35] tracking-[-0.02em] text-[var(--fg)] tabular-nums">
                    {mode === "tokens"
                      ? formatCompactTokens(card.tokens, lang)
                      : cardUnpriced
                        ? unpricedShortLabel
                        : money(card.costUsd, card.estimatedCostUsd > 0)}
                  </strong>
                </div>
                {!cardUnpriced && (
                  <div className="h-1.5 overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]">
                    <div
                      data-testid="usage-report-ratio-bar"
                      className="h-full rounded-[var(--r-pill)] bg-[var(--fg2)]"
                      style={{ width: `${Math.max(0, Math.min(100, card.ratio * 100))}%` }}
                    />
                  </div>
                )}
                {card.models.length > 0 && (
                  <dl className="mt-3 grid grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-1 text-[length:var(--t-2xs)]">
                    {card.models.map((m) => (
                      <div key={m.key} className="contents">
                        <dt className="truncate text-[var(--fg3)]">{m.label}</dt>
                        <dd className="text-right text-[var(--fg2)] tabular-nums">
                          {mode === "tokens"
                            ? formatCompactTokens(m.tokens, lang)
                            : isSeriesUnpriced(m)
                              ? unpricedShortLabel
                              : money(m.costUsd, m.estimatedCostUsd > 0)}
                        </dd>
                      </div>
                    ))}
                  </dl>
                )}
              </div>
            );
          })}
        </div>

        {!providerFilter && (report.series.model ?? []).length > 0 && (
          <div className="rounded-[var(--r-lg)] bg-[var(--lift)] px-4 py-3">
            <h4 className="mb-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              {lang === "ko" ? "모델별" : "By model"}
            </h4>
            <dl className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-1.5 text-[length:var(--t-2xs)]">
              {(report.series.model ?? []).map((m) => (
                <div key={m.key} className="contents">
                  <dt className="truncate text-[var(--fg2)]">{m.label}</dt>
                  <dd className="text-right text-[var(--fg)] tabular-nums">
                    {mode === "tokens"
                      ? formatCompactTokens(m.tokens, lang)
                      : isSeriesUnpriced(m)
                        ? unpricedShortLabel
                        : money(m.costUsd, m.estimatedCostUsd > 0)}
                  </dd>
                </div>
              ))}
            </dl>
          </div>
        )}

        {mode === "cost" && report.totals.unpricedTurns > 0 && (
          <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {lang === "ko"
              ? "가격을 모르는 모델은 합계에서 뺐어요."
              : "Unpriced models were excluded from the total."}
          </p>
        )}
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {mode === "cost" && isApiEquivalent(report.billing)
            ? lang === "ko"
              ? "구독은 API 값으로 셈했어요."
              : "Subscription usage is shown at API-equivalent value."
            : mode === "tokens"
              ? lang === "ko"
                ? "캐시는 앞에서 읽은 글을 다시 쓴 양이에요."
                : "Cache counts tokens reused from earlier reads."
              : null}
        </p>
      </div>
    );
  };

  return (
    <>
      <button
        type="button"
        aria-label={lang === "ko" ? "닫기" : "Close"}
        className="nara-scrim border-0 p-0"
        onClick={onClose}
      />
      <div
        ref={bindDialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={lang === "ko" ? "사용량" : "Usage"}
        data-part="sheet"
        data-shape="사용량"
        data-testid="usage-overlay"
        data-mobile={isMobile ? "true" : "false"}
        className={cn(
          "nara-usage-overlay fixed z-[41] flex flex-col bg-[var(--bg)] text-[var(--fg)] shadow-[var(--lift-2)] outline-none",
          !isMobile &&
            "top-1/2 left-1/2 h-[min(680px,calc(100dvh-32px))] max-h-[calc(100dvh-32px)] w-[min(760px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 rounded-[var(--r-xl)] px-2 pt-3",
        )}
      >
        <header
          className={cn("flex shrink-0 items-center gap-1 px-2", isMobile ? "h-12 pb-0" : "pb-3")}
        >
          {isMobile && (
            <button
              type="button"
              data-testid="usage-overlay-close"
              aria-label={lang === "ko" ? "뒤로" : "Back"}
              onClick={onClose}
              className="nara-focus-inset grid size-11 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
            >
              <ArrowLeft className="size-5" aria-hidden="true" />
            </button>
          )}
          <h2
            className={cn(
              "min-w-0 flex-1 truncate font-semibold whitespace-nowrap text-[var(--fg)]",
              isMobile ? "pl-1 text-[length:var(--t-title)]" : "text-[length:var(--t-h2)]",
            )}
          >
            {lang === "ko" ? "사용량" : "Usage"}
          </h2>
          {isMobile ? (
            <button
              type="button"
              data-testid="usage-mobile-filter-toggle"
              aria-expanded={mobileFiltersOpen}
              aria-label={
                lang === "ko"
                  ? `거르기, 지금 ${activeHostLabel}, ${activeAiLabel}`
                  : `Filters, ${activeHostLabel}, ${activeAiLabel}`
              }
              onClick={() => setMobileFiltersOpen((prev) => !prev)}
              className="nara-focus-inset relative grid size-11 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
            >
              <SlidersHorizontal className="size-5" aria-hidden="true" />
              {hasFilter && (
                <span
                  aria-hidden="true"
                  data-testid="usage-mobile-filter-dot"
                  className="absolute top-2.5 right-2.5 size-1.5 rounded-full bg-[var(--fg)]"
                />
              )}
            </button>
          ) : (
            <>
              <div className="flex shrink-0 items-center gap-2">{filterControls}</div>
              {tabSwitcher}
              {onRefreshLimits && (
                <button
                  type="button"
                  data-testid="usage-refresh-btn"
                  aria-label={
                    refreshing
                      ? lang === "ko"
                        ? "다시 재는 중"
                        : "Refreshing"
                      : lang === "ko"
                        ? "다시 재기"
                        : "Refresh"
                  }
                  aria-busy={refreshing}
                  disabled={disconnected || refreshing}
                  onClick={onRefreshLimits}
                  className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)] disabled:opacity-40"
                >
                  {refreshing ? (
                    <Loader2 className="size-4 animate-spin" aria-hidden="true" />
                  ) : (
                    <RefreshCw className="size-4" aria-hidden="true" />
                  )}
                </button>
              )}
              <button
                type="button"
                data-testid="usage-overlay-close"
                aria-label={lang === "ko" ? "닫기" : "Close"}
                onClick={onClose}
                className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
              >
                <X className="size-5" aria-hidden="true" />
              </button>
            </>
          )}
        </header>

        {isMobile && <div className="shrink-0 px-3 pt-2 pb-3">{tabSwitcher}</div>}

        {isMobile && mobileFiltersOpen && (
          <div
            data-testid="usage-mobile-filters"
            className="flex shrink-0 items-center gap-2 px-2 pb-3"
          >
            {filterControls}
          </div>
        )}

        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-6">
          {showConnectionNotice && (
            <div
              role="status"
              data-testid="usage-connection-notice"
              className="mb-4 flex items-center gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              <span className="min-w-0 flex-1">
                {offline && !retryingConnection
                  ? lang === "ko"
                    ? lastSyncedAt
                      ? `연결이 끊겨서 ${formatShortClock(lastSyncedAt, lang)} 값이에요. 이어지면 다시 잴 수 있어요.`
                      : "연결이 끊겨서 마지막으로 받은 값을 보여 줘요. 이어지면 다시 잴 수 있어요."
                    : "Offline. Showing the last received values until reconnected."
                  : lang === "ko"
                    ? lastSyncedAt
                      ? `다시 연결하는 중이에요. ${formatShortClock(lastSyncedAt, lang)} 값을 보여 줘요.`
                      : "다시 연결하는 중이에요. 마지막으로 받은 값을 보여 줘요."
                    : "Reconnecting. Showing the last received values."}
              </span>
              {offline && onRetryConnection && (
                <button
                  type="button"
                  data-testid="usage-connection-retry"
                  disabled={retryingConnection}
                  onClick={onRetryConnection}
                  className="btn sm shrink-0 px-[var(--s2_5u)] disabled:opacity-40 max-md:min-h-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  {lang === "ko" ? "다시 연결" : "Reconnect"}
                </button>
              )}
            </div>
          )}
          {refreshNotice && (
            <p
              role="status"
              data-testid="usage-refresh-notice"
              className="mb-3 rounded-[var(--r-md)] bg-[var(--hov)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--fg2)]"
            >
              {refreshNotice}
            </p>
          )}

          {tab === "limits" ? renderLimitsBody() : renderReportBody(tab)}

          <div className="mt-5 space-y-0.5">
            {isMobile && onRefreshLimits && (
              <button
                type="button"
                data-testid="usage-refresh-btn"
                aria-busy={refreshing}
                disabled={disconnected || refreshing}
                onClick={onRefreshLimits}
                className="nara-focus-inset flex min-h-12 w-full items-center gap-3 rounded-[var(--r-md)] px-2 text-left text-[length:var(--t-body)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40"
              >
                {refreshing ? (
                  <Loader2
                    className="size-5 shrink-0 animate-spin text-[var(--fg3)]"
                    aria-hidden="true"
                  />
                ) : (
                  <RefreshCw className="size-5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                )}
                <span className="min-w-0 flex-1 font-medium">
                  {refreshing
                    ? lang === "ko"
                      ? "다시 재는 중"
                      : "Refreshing"
                    : lang === "ko"
                      ? "다시 재기"
                      : "Refresh"}
                </span>
              </button>
            )}
            {onNavigate && (
              <button
                type="button"
                onClick={() => onNavigate("/reports")}
                className="nara-focus-inset flex min-h-11 w-full items-center gap-3 rounded-[var(--r-md)] px-2 text-left text-[length:var(--t-body)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:min-h-12"
              >
                <BarChart3 className="size-5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                <span className="min-w-0 flex-1">
                  {lang === "ko" ? "어디에 썼나요" : "Breakdown"}
                </span>
                <ChevronRight className="size-4 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
              </button>
            )}
          </div>
        </div>
      </div>
    </>
  );
}

export function NaraUsageOverlayHost() {
  const storeOpen = useUiStore((s) => s.usageOverlayOpen);
  const setStoreOpen = useUiStore((s) => s.setUsageOverlayOpen);
  const onUsageRoute = useRouterState({
    select: (s) => s.location.pathname === "/usage" || s.location.pathname.startsWith("/usage/"),
  });
  const open = storeOpen || onUsageRoute;
  const { lang } = useI18n();
  const viewport = useViewport();
  const isLandscape = useShortLandscape();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const offline = useClientDisconnected();
  const connectionLost = useLiveConnectionLost();
  const disconnected = offline || connectionLost;
  const hostName = useConnectionStore((s) => s.hostResources?.hostName?.trim());
  const providers = useCachedProviders() ?? [];
  const [tab, setTab] = useState<UsageOverlayTab>("limits");
  const [range, setRange] = useState<UsageOverlayRange>("week");
  const [hostFilter, setHostFilter] = useState("");
  const [providerFilter, setProviderFilter] = useState("");
  const [refreshNotice, setRefreshNotice] = useState<{
    kind: "cooldown" | "error";
    text: string;
  } | null>(null);
  const [checkingConnection, setCheckingConnection] = useState(false);
  const [disconnectEpoch, setDisconnectEpoch] = useState(0);
  const [wasDisconnected, setWasDisconnected] = useState(disconnected);
  const [refreshErrorEpoch, setRefreshErrorEpoch] = useState<number | null>(null);
  const nowMs = useNow();

  const limitsQuery = useRateLimits(open && !disconnected);
  const refreshMutation = useRefreshHostRateLimits();
  const { reset: resetRefresh } = refreshMutation;

  if (wasDisconnected !== disconnected) {
    setWasDisconnected(disconnected);
    if (wasDisconnected && !disconnected) {
      setDisconnectEpoch((epoch) => epoch + 1);
      setRefreshNotice((prev) => (prev?.kind === "error" ? null : prev));
    }
  }

  const todayKey = localToday(new Date(nowMs));
  const dates = useMemo(
    () => formatUsageRangeDates(range, new Date(`${todayKey}T12:00:00`)),
    [range, todayKey],
  );
  const reportQuery = useUsageReport(
    open && tab !== "limits"
      ? {
          from: dates.from,
          to: dates.to,
          tzOffsetMinutes: localTzOffsetMinutes(),
          ...(providerFilter ? { provider: providerFilter } : {}),
        }
      : null,
    !disconnected,
  );

  const localHostId = "local";
  const localHostName =
    hostName ||
    (lang === "ko"
      ? isMacPlatform()
        ? "이 Mac"
        : "이 컴퓨터"
      : isMacPlatform()
        ? "This Mac"
        : "This computer");

  const hosts = useMemo<UsageHostOption[]>(
    () => [{ id: localHostId, name: localHostName, isLocal: true, offline }],
    [localHostName, offline],
  );

  const limitsInputs = useMemo<MultiHostLimitsInput[]>(() => {
    if (!limitsQuery.data) return [];
    return [
      {
        hostId: localHostId,
        hostName: localHostName,
        hostOffline: offline,
        data: limitsQuery.data,
      },
    ];
  }, [limitsQuery.data, localHostName, offline]);

  const groups = useMemo(
    () =>
      groupUsageLimitProviders(limitsInputs, {
        hostFilter,
        providerFilter,
        providers,
        nowMs,
        lang,
      }),
    [limitsInputs, hostFilter, providerFilter, providers, nowMs, lang],
  );

  const hasCurrentRefreshError = refreshMutation.isError && refreshErrorEpoch === disconnectEpoch;
  const staleErrorTargets = useMemo(() => {
    if (hasCurrentRefreshError || (limitsQuery.isError && limitsQuery.data)) {
      return [localHostName];
    }
    return [];
  }, [hasCurrentRefreshError, limitsQuery.isError, limitsQuery.data, localHostName]);

  const handleClose = useCallback(() => {
    setRefreshErrorEpoch(null);
    setRefreshNotice(null);
    resetRefresh();
    setStoreOpen(false);
    if (onUsageRoute) void navigate({ to: "/" });
  }, [navigate, onUsageRoute, resetRefresh, setStoreOpen]);

  const handleRetryConnection = useCallback(() => {
    if (checkingConnection) return;
    setCheckingConnection(true);
    void probeHostHealth(client, queryClient).finally(() => {
      setCheckingConnection(false);
    });
  }, [checkingConnection, client, queryClient]);

  const handleRefresh = useCallback(() => {
    if (disconnected || refreshMutation.isPending) return;
    const waitSeconds = computeEarliestCooldownSeconds(groups, Date.now());
    if (waitSeconds !== null && waitSeconds > 0) {
      setRefreshNotice({
        kind: "cooldown",
        text:
          lang === "ko"
            ? `${waitSeconds}초 뒤에 다시 잴 수 있어요.`
            : `Try refreshing again in ${waitSeconds}s.`,
      });
      return;
    }
    setRefreshErrorEpoch(null);
    setRefreshNotice(null);
    refreshMutation.mutate(undefined, {
      onSuccess: () => {
        setRefreshErrorEpoch(null);
      },
      onError: () => {
        setRefreshErrorEpoch(disconnectEpoch);
        setRefreshNotice({
          kind: "error",
          text:
            lang === "ko"
              ? `${localHostName} 한도를 새로고침하지 못했어요.`
              : `Could not refresh limits for ${localHostName}.`,
        });
      },
    });
  }, [disconnected, disconnectEpoch, refreshMutation, groups, lang, localHostName]);

  const handleNavigate = useCallback(
    (path: string) => {
      setRefreshErrorEpoch(null);
      setRefreshNotice(null);
      resetRefresh();
      setStoreOpen(false);
      void navigate({ to: path });
    },
    [navigate, resetRefresh, setStoreOpen],
  );

  const visibleRefreshNotice =
    refreshNotice === null
      ? null
      : refreshNotice.kind === "error" &&
          (offline || connectionLost || (tab === "limits" && staleErrorTargets.length > 0))
        ? null
        : refreshNotice.text;

  return (
    <NaraUsageOverlay
      open={open}
      onClose={handleClose}
      limitsInputs={limitsInputs}
      limitsLoading={limitsQuery.isLoading}
      limitsError={limitsQuery.isError}
      staleErrorTargets={staleErrorTargets}
      onRefreshLimits={handleRefresh}
      refreshing={refreshMutation.isPending}
      refreshNotice={visibleRefreshNotice}
      hosts={hosts}
      providerDescriptors={providers}
      report={reportQuery.data}
      reportLoading={reportQuery.isLoading}
      reportError={reportQuery.isError}
      tab={tab}
      onTabChange={setTab}
      range={range}
      onRangeChange={setRange}
      hostFilter={hostFilter}
      onHostFilterChange={setHostFilter}
      providerFilter={providerFilter}
      onProviderFilterChange={setProviderFilter}
      offline={offline}
      connectionLost={connectionLost}
      hasShellConnectionBanner={false}
      onRetryConnection={handleRetryConnection}
      retryingConnection={checkingConnection}
      isMobile={viewport.phone}
      isLandscape={isLandscape}
      lang={lang}
      nowMs={nowMs}
      onNavigate={handleNavigate}
    />
  );
}
