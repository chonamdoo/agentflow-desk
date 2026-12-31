import type { QuotaOrigin, UiLanguage, UsageReport } from "@codeden/contracts";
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
import { enShell } from "@/lib/i18n/messages/en-shell";
import { koShell } from "@/lib/i18n/messages/ko-shell";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useCachedProviders } from "@/lib/queries";
import { isMacPlatform } from "@/lib/shortcuts";
import { formatQuotaInstant, isDistinctTimeZone } from "@/lib/usage-limit";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";
import { useNaraSheetGuard } from "./nara-sheet";
import {
  buildUsageProviderOptions,
  collectStaleUsageTargets,
  computeAccountReportGroups,
  computeEarliestCooldownSeconds,
  computeProviderReportGroups,
  computeTokenBreakdown,
  flattenUsageLimitAccounts,
  formatCompactTokens,
  formatShortClock,
  formatUsageRangeDates,
  groupUsageLimitProviders,
  isAllUsageUnpriced,
  type MultiHostLimitsInput,
  maskAccountIdHint,
  quotaOriginLabel,
  quotaScopeLabel,
  resolveTotalsTokens,
  type UsageAccountGroupView,
  type UsageAccountReportCard,
  type UsageGroupMode,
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
  usedPercentDisplay,
  remainingTimePercent,
  isSubOnePercent = false,
  isLow = false,
  isExhausted,
  tall = false,
  lang,
}: {
  label: string;
  remainingPercent: number | null;
  usedPercentDisplay: number | null;
  remainingTimePercent: number | null;
  isSubOnePercent?: boolean;
  isLow?: boolean;
  isExhausted: boolean;
  tall?: boolean;
  lang: UiLanguage;
}) {
  if (remainingPercent === null) return null;
  const barWidth = isSubOnePercent ? 1 : Math.max(0, Math.min(100, remainingPercent));
  const used = usedPercentDisplay ?? Math.max(0, 100 - remainingPercent);
  const ariaLabel =
    lang === "ko"
      ? `${label}: 호출량 한도 ${isSubOnePercent ? "1% 미만 남음" : `${remainingPercent}% 남음`}(${isSubOnePercent ? "99% 초과 사용" : `${used}% 사용`}${isExhausted ? ", 소진됨" : isLow ? ", 곧 차요" : ""}), 막대 방향 남음${remainingTimePercent !== null ? `, 초기화까지 남은 시간 ${Math.round(remainingTimePercent)}%(호출량 아님)` : ""}`
      : `${label}: usage limit ${isSubOnePercent ? "< 1% left" : `${remainingPercent}% left`} (${isSubOnePercent ? "> 99% used" : `${used}% used`}${isExhausted ? ", exhausted" : isLow ? ", low" : ""}), bar shows remaining${remainingTimePercent !== null ? `, ${Math.round(remainingTimePercent)}% time until reset (not call quota)` : ""}`;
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
          style={{ width: `${barWidth}%` }}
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

function QuotaOriginBadge({
  origin,
  sharedAccountCount,
  lang,
}: {
  origin: QuotaOrigin;
  sharedAccountCount?: number | null;
  lang: UiLanguage;
}) {
  const base = quotaOriginLabel(origin, lang);
  const text =
    origin === "shared" && sharedAccountCount && sharedAccountCount > 1
      ? lang === "ko"
        ? `${base} · ${sharedAccountCount}개 계정`
        : `${base} · ${sharedAccountCount} accts`
      : base;
  return (
    <span
      data-testid="usage-quota-origin-badge"
      data-origin={origin}
      className={cn(
        "inline-flex shrink-0 items-center rounded-[var(--r-sm)] px-1.5 py-0.5 text-[length:var(--t-2xs)] font-medium",
        origin === "zero"
          ? "bg-[color-mix(in_srgb,var(--failed)_14%,transparent)] text-[var(--failed)]"
          : origin === "stale"
            ? "bg-[var(--ambs)] text-[var(--amb)]"
            : "bg-[var(--s3)] text-[var(--fg2)]",
      )}
    >
      {text}
    </span>
  );
}

function formatRemainingText(
  remainingPercent: number | null,
  isSubOnePercent: boolean,
  statusLabel: string | null,
  lang: UiLanguage,
): string {
  if (remainingPercent === null) {
    return statusLabel ?? (lang === "ko" ? "확인 안 됨" : "Unknown");
  }
  if (isSubOnePercent) {
    return lang === "ko" ? "1% 미만 남음" : "< 1% left";
  }
  return lang === "ko" ? `${remainingPercent}% 남음` : `${remainingPercent}% left`;
}

function formatUsedPairText(row: UsageLimitRowView, lang: UiLanguage): string | null {
  if (row.isStale || row.isExpired) {
    if (row.lastRemainingPercent !== null && row.lastUsedPercent !== null) {
      return lang === "ko"
        ? `이전 측정 ${row.lastRemainingPercent}% 남음 · ${row.lastUsedPercent}% 사용`
        : `Previous ${row.lastRemainingPercent}% left · ${row.lastUsedPercent}% used`;
    }
    return null;
  }
  if (row.remainingPercent === null) {
    if (row.isLimited) return null;
    return lang === "ko" ? "측정 기록 없음 (0% 아님)" : "No reading (not 0%)";
  }
  if (row.isSubOnePercent) {
    return lang === "ko" ? "99% 초과 사용" : "> 99% used";
  }
  const used = row.usedPercentDisplay ?? Math.max(0, 100 - row.remainingPercent);
  return lang === "ko" ? `${used}% 사용` : `${used}% used`;
}

function LimitRowCard({
  row,
  measuredAtLabel,
  mobile,
  nowMs,
  lang,
  showOrigin = false,
  serverTimeZone,
}: {
  row: UsageLimitRowView;
  measuredAtLabel: string;
  mobile: boolean;
  nowMs: number;
  lang: UiLanguage;
  showOrigin?: boolean;
  serverTimeZone?: string | null;
}) {
  const remainingText = formatRemainingText(
    row.remainingPercent,
    row.isSubOnePercent,
    row.statusLabel,
    lang,
  );
  const usedPairText = formatUsedPairText(row, lang);
  const effectiveMeasuredAt = formatShortClock(row.measuredAt, lang, nowMs) || measuredAtLabel;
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
  const nowDate = new Date(nowMs);
  const resetInstantText =
    row.resetsAt !== null
      ? formatQuotaInstant(row.resetsAt, lang, nowDate, { alwaysDate: true })
      : "";
  const serverResetInstantText =
    row.resetsAt !== null && serverTimeZone && isDistinctTimeZone(serverTimeZone, row.resetsAt)
      ? formatQuotaInstant(row.resetsAt, lang, nowDate, {
          timeZone: serverTimeZone,
          alwaysDate: true,
        })
      : "";
  const shouldShowOrigin =
    showOrigin ||
    row.quotaOrigin === "shared" ||
    row.quotaOrigin === "stale" ||
    row.quotaOrigin === "unknown" ||
    row.quotaOrigin === "zero" ||
    row.usedPercentDisplay === 0;
  const mutedHero =
    row.isStale || row.isExpired || (row.remainingPercent === null && !row.isExhausted);

  if (mobile) {
    return (
      <div className="min-w-0" data-testid="usage-limit-row" data-window-id={row.windowId}>
        <div className="flex items-center gap-2 text-[length:var(--t-ui)]">
          <span className="min-w-0 flex-1 font-medium text-[var(--fg)] [overflow-wrap:anywhere]">
            {row.label}
          </span>
          {shouldShowOrigin && <QuotaOriginBadge origin={row.quotaOrigin} lang={lang} />}
          {row.isLow && <LowWarningBadge lang={lang} />}
          <strong
            className={cn(
              "shrink-0 font-semibold tabular-nums",
              row.isExhausted
                ? "text-[var(--failed)]"
                : mutedHero
                  ? "text-[var(--fg3)]"
                  : "text-[var(--fg)]",
            )}
          >
            {remainingText}
          </strong>
        </div>
        {usedPairText && (
          <div
            data-testid="usage-used-pair"
            className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums"
          >
            {usedPairText}
          </div>
        )}
        <LimitBar
          label={row.label}
          remainingPercent={row.remainingPercent}
          usedPercentDisplay={row.usedPercentDisplay}
          remainingTimePercent={row.remainingTimePercent}
          isSubOnePercent={row.isSubOnePercent}
          isLow={row.isLow}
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
        {(resetInstantText ||
          serverResetInstantText ||
          row.remainingTimePercent !== null ||
          row.isStale) && (
          <div className="mt-1 space-y-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
            {resetInstantText && (
              <div
                className="flex items-center justify-between gap-2"
                data-testid="usage-reset-instant"
              >
                <span>{lang === "ko" ? "한도 초기화" : "Limit resets"}</span>
                <span className="font-medium text-[var(--fg2)]">{resetInstantText}</span>
              </div>
            )}
            {serverResetInstantText && (
              <div
                className="flex items-center justify-between gap-2"
                data-testid="usage-reset-server-tz"
              >
                <span>{lang === "ko" ? "서버 시간대 기준" : "Server timezone"}</span>
                <span>{serverResetInstantText}</span>
              </div>
            )}
            {row.remainingTimePercent !== null && (
              <div
                className="flex items-center justify-between gap-2"
                data-testid="usage-time-ratio"
              >
                <span>
                  {lang === "ko"
                    ? "구간 남은 시간 (호출량 아님)"
                    : "Window time left (not call quota)"}
                </span>
                <span>{Math.round(row.remainingTimePercent)}%</span>
              </div>
            )}
            {row.isStale && (
              <p className="text-[var(--fg3)]">
                {lang === "ko"
                  ? "이전 기록이라 최신 막대를 그리지 않아요."
                  : "Previous reading; live bar is hidden."}
              </p>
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
        <span className="flex min-w-0 flex-wrap items-center gap-1.5 font-medium [overflow-wrap:anywhere]">
          <span>{row.label}</span>
          {shouldShowOrigin && <QuotaOriginBadge origin={row.quotaOrigin} lang={lang} />}
        </span>
        {effectiveMeasuredAt && (
          <time className="shrink-0 text-[var(--fg3)] tabular-nums">{effectiveMeasuredAt}</time>
        )}
      </div>
      <div className="mt-1 mb-2 flex flex-wrap items-baseline gap-x-2 gap-y-1">
        <strong
          className={cn(
            "text-[length:var(--t-hero)] font-semibold leading-[1.35] tracking-[-0.02em] tabular-nums",
            row.isExhausted
              ? "text-[var(--failed)]"
              : mutedHero
                ? "text-[var(--fg3)]"
                : "text-[var(--fg)]",
          )}
        >
          {remainingText}
        </strong>
        {usedPairText && (
          <span
            data-testid="usage-used-pair"
            className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums"
          >
            {usedPairText}
          </span>
        )}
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
        usedPercentDisplay={row.usedPercentDisplay}
        remainingTimePercent={row.remainingTimePercent}
        isSubOnePercent={row.isSubOnePercent}
        isLow={row.isLow}
        isExhausted={row.isExhausted}
        lang={lang}
      />
      {(resetInstantText ||
        serverResetInstantText ||
        row.remainingTimePercent !== null ||
        row.isStale) && (
        <div className="mt-2 space-y-1 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
          {resetInstantText && (
            <div
              className="flex items-center justify-between gap-2"
              data-testid="usage-reset-instant"
            >
              <span>{lang === "ko" ? "한도 초기화" : "Limit resets"}</span>
              <span className="font-medium text-[var(--fg2)]">{resetInstantText}</span>
            </div>
          )}
          {serverResetInstantText && (
            <div
              className="flex items-center justify-between gap-2"
              data-testid="usage-reset-server-tz"
            >
              <span>{lang === "ko" ? "서버 시간대 기준" : "Server timezone"}</span>
              <span>{serverResetInstantText}</span>
            </div>
          )}
          {row.remainingTimePercent !== null && (
            <div className="flex items-center justify-between gap-2" data-testid="usage-time-ratio">
              <span>
                {lang === "ko"
                  ? "구간 남은 시간 (호출량 아님)"
                  : "Window time left (not call quota)"}
              </span>
              <span>
                {Math.round(row.remainingTimePercent)}%{row.paceLabel ? ` · ${row.paceLabel}` : ""}
              </span>
            </div>
          )}
          {row.isStale && (
            <p className="text-[var(--fg3)]">
              {lang === "ko"
                ? "이전 기록이라 최신 막대를 그리지 않아요."
                : "Previous reading; live bar is hidden."}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

function ProviderLimitGroup({
  group,
  hostFiltered,
  mobile,
  expandedKeys,
  onToggleAccount,
  onSelectAccount,
  nowMs,
  lang,
  serverTimeZone,
}: {
  group: UsageProviderGroupView;
  hostFiltered: boolean;
  mobile: boolean;
  expandedKeys: ReadonlySet<string>;
  onToggleAccount: (key: string) => void;
  onSelectAccount?: (key: string) => void;
  nowMs: number;
  lang: UiLanguage;
  serverTimeZone?: string | null;
}) {
  const renderAccountSubtitle = (account: UsageAccountGroupView, includeTime: boolean) => {
    const parts: string[] = [];
    if (account.displaySuffix) parts.push(account.displaySuffix);
    if (!hostFiltered && account.hostName) parts.push(account.hostName);
    if (account.stale && !account.billingInactive) {
      parts.push(lang === "ko" ? "새로고침 대기" : "Stale");
    }
    if (includeTime && !account.billingInactive && account.measuredAt) {
      const clock = formatShortClock(account.measuredAt, lang, nowMs);
      if (clock) parts.push(clock);
    }
    return parts.join(" · ");
  };

  const renderDetailBtn = (accountKey: string) =>
    onSelectAccount ? (
      <button
        type="button"
        data-testid="usage-account-detail-btn"
        onClick={() => onSelectAccount(accountKey)}
        className="nara-focus-inset inline-flex shrink-0 items-center gap-0.5 rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
      >
        <span>{lang === "ko" ? "상세" : "Details"}</span>
        <ChevronRight className="size-3.5" aria-hidden="true" />
      </button>
    ) : null;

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
          const measuredClock = formatShortClock(account.measuredAt, lang, nowMs);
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
                      serverTimeZone={serverTimeZone}
                    />
                  ))}
                </div>
              </>
            );

          if (isFirst) {
            return (
              <div key={account.key} data-testid="usage-account-primary">
                {mobile ? (
                  <div className="mt-1 flex items-center gap-2">
                    <p className="min-w-0 flex-1 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                      {[account.accountLabel, subtitle].filter(Boolean).join(" · ")}
                    </p>
                    {(account.quotaOrigin === "shared" ||
                      account.quotaOrigin === "stale" ||
                      account.quotaOrigin === "unknown") && (
                      <QuotaOriginBadge
                        origin={account.quotaOrigin}
                        sharedAccountCount={account.sharedAccountCount}
                        lang={lang}
                      />
                    )}
                    {renderDetailBtn(account.key)}
                  </div>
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
                    {(account.quotaOrigin === "shared" ||
                      account.quotaOrigin === "stale" ||
                      account.quotaOrigin === "unknown") && (
                      <QuotaOriginBadge
                        origin={account.quotaOrigin}
                        sharedAccountCount={account.sharedAccountCount}
                        lang={lang}
                      />
                    )}
                    <span className="ml-auto">{renderDetailBtn(account.key)}</span>
                  </div>
                )}
                {cardsGrid}
              </div>
            );
          }

          const collapsedLabel =
            account.statusLabel ??
            (account.lowestRemainingPercent !== null
              ? formatRemainingText(
                  account.lowestRemainingPercent,
                  account.isSubOnePercent,
                  null,
                  lang,
                )
              : lang === "ko"
                ? "아직 몰라요"
                : "Unknown");
          const showLowBadge =
            account.statusLabel === null &&
            account.lowestRemainingPercent !== null &&
            account.isLowestLow;

          return (
            <div key={account.key} className="mt-2" data-testid="usage-account-accordion">
              <div className="flex items-center gap-1">
                <button
                  type="button"
                  aria-expanded={isExpanded}
                  data-testid="usage-account-accordion-toggle"
                  onClick={() => onToggleAccount(account.key)}
                  className="nara-focus-inset flex min-h-10 min-w-0 flex-1 items-center gap-3 rounded-[var(--r-md)] px-2 py-1.5 text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:min-h-12"
                >
                  <span className="min-w-0 flex-1">
                    <span className="flex flex-wrap items-center gap-1.5">
                      <b className="font-medium text-[var(--fg)] [overflow-wrap:anywhere]">
                        {account.accountLabel}
                      </b>
                      {(account.quotaOrigin === "shared" ||
                        account.quotaOrigin === "stale" ||
                        account.quotaOrigin === "unknown") && (
                        <QuotaOriginBadge
                          origin={account.quotaOrigin}
                          sharedAccountCount={account.sharedAccountCount}
                          lang={lang}
                        />
                      )}
                    </span>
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
                {renderDetailBtn(account.key)}
              </div>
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

function DailySeriesBars({
  days,
  values,
  mode,
  lang,
}: {
  days: readonly string[];
  values: readonly number[];
  mode: "cost" | "tokens";
  lang: UiLanguage;
}) {
  if (days.length <= 1) return null;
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
  const values = days.map((_, i) =>
    (report.series.provider ?? []).reduce(
      (sum, s) => sum + (mode === "tokens" ? (s.dailyTokens[i] ?? 0) : (s.dailyCostUsd[i] ?? 0)),
      0,
    ),
  );
  return <DailySeriesBars days={days} values={values} mode={mode} lang={lang} />;
}

function AccountLimitRowCard({
  account,
  hostFiltered,
  onSelect,
  nowMs,
  lang,
}: {
  account: UsageAccountGroupView;
  hostFiltered: boolean;
  onSelect: (key: string) => void;
  nowMs: number;
  lang: UiLanguage;
}) {
  const statusText = account.billingInactive
    ? lang === "ko"
      ? "결제 중단"
      : "Billing paused"
    : (account.statusLabel ??
      formatRemainingText(
        account.lowestRemainingPercent,
        account.isSubOnePercent,
        account.unavailableReason,
        lang,
      ));
  const subtitleParts: string[] = [account.providerDisplayName];
  if (account.displaySuffix) subtitleParts.push(account.displaySuffix);
  if (!hostFiltered && account.hostName) subtitleParts.push(account.hostName);
  if (account.measuredAt && !account.billingInactive) {
    const clock = formatShortClock(account.measuredAt, lang, nowMs);
    if (clock) subtitleParts.push(clock);
  }
  return (
    <button
      type="button"
      data-testid="usage-limit-account-card"
      data-account-id={account.accountId}
      onClick={() => onSelect(account.key)}
      className="nara-focus-inset flex w-full items-center gap-3 rounded-[var(--r-lg)] bg-[var(--lift)] px-4 py-3 text-left hover:bg-[var(--s2)]"
    >
      <ProviderMark provider={account.provider} className="size-5 shrink-0" />
      <span className="min-w-0 flex-1">
        <span className="flex flex-wrap items-center gap-1.5">
          <strong className="text-[length:var(--t-ui)] font-semibold text-[var(--fg)] [overflow-wrap:anywhere]">
            {account.accountLabel}
          </strong>
          <QuotaOriginBadge
            origin={account.quotaOrigin}
            sharedAccountCount={account.sharedAccountCount}
            lang={lang}
          />
        </span>
        <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {subtitleParts.join(" · ")}
        </span>
      </span>
      <span className="flex shrink-0 items-center gap-2">
        {account.isLowestLow && !account.statusLabel && <LowWarningBadge lang={lang} />}
        <span
          className={cn(
            "text-[length:var(--t-ui)] font-semibold tabular-nums",
            account.statusCritical || account.isExhausted
              ? "text-[var(--failed)]"
              : "text-[var(--fg)]",
          )}
        >
          {statusText}
        </span>
        <ChevronRight className="size-4 text-[var(--fg4)]" aria-hidden="true" />
      </span>
    </button>
  );
}

function AccountDetailView({
  account,
  reportCard,
  reportLoading,
  reportError,
  reportMissing,
  disconnected,
  mode,
  rangeControls,
  mobile,
  nowMs,
  lang,
  serverTimeZone,
  onBack,
  onRetryReport,
  onNavigateSettings,
}: {
  account: UsageAccountGroupView | null;
  reportCard: UsageAccountReportCard | null;
  reportLoading: boolean;
  reportError: boolean;
  reportMissing: boolean;
  disconnected: boolean;
  mode: "cost" | "tokens";
  rangeControls: React.ReactNode;
  mobile: boolean;
  nowMs: number;
  lang: UiLanguage;
  serverTimeZone?: string | null;
  onBack: () => void;
  onRetryReport?: () => void;
  onNavigateSettings?: () => void;
}) {
  const provider = account?.provider ?? reportCard?.provider ?? "";
  const providerName = account?.providerDisplayName ?? reportCard?.providerDisplayName ?? provider;
  const label = account?.accountLabel ?? reportCard?.accountLabel ?? "";
  const accountId = account?.accountId ?? reportCard?.accountId ?? "";
  const idHint = maskAccountIdHint(accountId);
  const measuredClock = formatShortClock(account?.measuredAt, lang, nowMs);
  const reportUnpriced =
    reportCard !== null &&
    (reportCard.costStatus === "unknown" ||
      (reportCard.resolvedCostUsd === null &&
        reportCard.costUsd === 0 &&
        reportCard.unpricedTurns > 0));

  return (
    <div className="space-y-4" data-testid="usage-account-detail">
      <div className="flex items-center gap-2">
        <button
          type="button"
          data-testid="usage-account-detail-back"
          onClick={onBack}
          className="nara-focus-inset inline-flex min-h-9 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--lift)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
        >
          <ArrowLeft className="size-4" aria-hidden="true" />
          <span>{lang === "ko" ? "목록으로" : "Back"}</span>
        </button>
        <div className="flex min-w-0 flex-1 items-center gap-2">
          {provider && <ProviderMark provider={provider} className="size-5 shrink-0" />}
          <div className="min-w-0">
            <h3 className="truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
              {label}
            </h3>
            <p className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {[providerName, idHint, account?.hostName].filter(Boolean).join(" · ")}
            </p>
          </div>
        </div>
      </div>

      {account && (
        <section className="space-y-2 rounded-[var(--r-lg)] bg-[var(--lift)] p-4">
          <div className="flex flex-wrap items-center gap-2">
            <QuotaOriginBadge
              origin={account.quotaOrigin}
              sharedAccountCount={account.sharedAccountCount}
              lang={lang}
            />
            <span className="rounded-[var(--r-sm)] bg-[var(--bg)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg2)] dark:bg-[var(--sunk)]">
              {quotaScopeLabel(account.quotaScope, lang)}
            </span>
            {measuredClock && (
              <span className="ml-auto text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                {measuredClock}
              </span>
            )}
          </div>
          {account.quotaOrigin === "shared" && (
            <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {lang === "ko"
                ? "공유 풀의 실측 한도입니다. 계정 수로 나누거나 복제하지 않았어요."
                : "Shared pool measurement. Not split or duplicated across accounts."}
            </p>
          )}
          {account.sharedPoolId && (
            <p className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
              {lang === "ko"
                ? `풀 ID · ${account.sharedPoolId}`
                : `Pool ID · ${account.sharedPoolId}`}
            </p>
          )}
          {account.windows.length === 0 ? (
            <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {account.unavailableReason ??
                account.statusLabel ??
                (lang === "ko" ? "아직 측정된 한도가 없어요." : "No limit reading yet.")}
            </p>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,260px),1fr))] gap-2 pt-1">
              {account.windows.map((row) => (
                <LimitRowCard
                  key={row.key}
                  row={row}
                  measuredAtLabel={measuredClock}
                  mobile={mobile}
                  nowMs={nowMs}
                  lang={lang}
                  showOrigin
                  serverTimeZone={serverTimeZone}
                />
              ))}
            </div>
          )}
        </section>
      )}

      <section className="space-y-3 rounded-[var(--r-lg)] bg-[var(--lift)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h4 className="text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
            {lang === "ko" ? "기간 사용량" : "Period usage"}
          </h4>
          {rangeControls}
        </div>
        {!reportCard ? (
          reportLoading ? (
            <div
              data-testid="usage-account-detail-loading"
              className="space-y-2 py-1"
              aria-busy="true"
            >
              <div className="h-6 w-32 rounded-[var(--r-md)] bg-[var(--s2)]" />
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {lang === "ko" ? "사용 기록을 불러오는 중이에요." : "Loading usage report."}
              </p>
            </div>
          ) : reportError ? (
            <div data-testid="usage-account-detail-error" className="space-y-2">
              <p className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                {lang === "ko" ? "사용 기록을 불러오지 못했어요." : "Could not load usage report."}
              </p>
              {onRetryReport && (
                <button
                  type="button"
                  data-testid="usage-account-detail-retry-btn"
                  disabled={disconnected}
                  onClick={onRetryReport}
                  className="nara-focus-inset inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] disabled:opacity-40"
                >
                  {lang === "ko" ? "다시 시도" : "Retry"}
                </button>
              )}
            </div>
          ) : disconnected ? (
            <p
              data-testid="usage-account-detail-unavailable"
              className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {lang === "ko"
                ? "연결이 끊겨 사용 기록을 확인할 수 없어요."
                : "Cannot check usage report while disconnected."}
            </p>
          ) : reportMissing ? (
            <p
              data-testid="usage-account-detail-unavailable"
              className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {lang === "ko"
                ? "아직 사용 기록을 받지 못했어요."
                : "Usage report has not been received yet."}
            </p>
          ) : (
            <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {lang === "ko"
                ? "선택한 기간에 이 계정의 사용 기록이 없어요."
                : "No usage recorded for this account in the selected period."}
            </p>
          )
        ) : (
          <>
            <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
              <strong className="text-[length:var(--t-hero)] font-semibold text-[var(--fg)] tabular-nums">
                {formatCompactTokens(reportCard.tokens, lang)}
              </strong>
              <span className="text-[length:var(--t-ui)] text-[var(--fg2)] tabular-nums">
                {reportUnpriced
                  ? lang === "ko"
                    ? "가격 모름"
                    : "Unpriced"
                  : money(reportCard.costUsd, reportCard.estimatedCostUsd > 0)}
              </span>
              <span className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                {lang === "ko" ? `${reportCard.turns}턴` : `${reportCard.turns} turns`}
              </span>
            </div>
            {(reportCard.inputTokens > 0 ||
              reportCard.outputTokens > 0 ||
              reportCard.cacheTokens > 0) && (
              <dl className="grid grid-cols-3 gap-2 text-[length:var(--t-2xs)]">
                <div>
                  <dt className="text-[var(--fg3)]">{lang === "ko" ? "입력" : "Input"}</dt>
                  <dd className="font-semibold text-[var(--fg)] tabular-nums">
                    {formatCompactTokens(reportCard.inputTokens, lang)}
                  </dd>
                </div>
                <div>
                  <dt className="text-[var(--fg3)]">{lang === "ko" ? "출력" : "Output"}</dt>
                  <dd className="font-semibold text-[var(--fg)] tabular-nums">
                    {formatCompactTokens(reportCard.outputTokens, lang)}
                  </dd>
                </div>
                <div>
                  <dt className="text-[var(--fg3)]">{lang === "ko" ? "캐시" : "Cache"}</dt>
                  <dd className="font-semibold text-[var(--fg)] tabular-nums">
                    {formatCompactTokens(reportCard.cacheTokens, lang)}
                  </dd>
                </div>
              </dl>
            )}
            <DailySeriesBars
              days={reportCard.dailyDays}
              values={mode === "tokens" ? reportCard.dailyTokens : reportCard.dailyCostUsd}
              mode={mode}
              lang={lang}
            />
          </>
        )}
      </section>

      {onNavigateSettings && (
        <button
          type="button"
          data-testid="usage-account-detail-settings"
          onClick={onNavigateSettings}
          className="nara-focus-inset flex min-h-10 w-full items-center justify-between rounded-[var(--r-md)] bg-[var(--lift)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
        >
          <span>{lang === "ko" ? "계정 설정으로" : "Open account settings"}</span>
          <ChevronRight className="size-4 text-[var(--fg4)]" aria-hidden="true" />
        </button>
      )}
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
  onRetryReport?: () => void;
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
  groupMode?: UsageGroupMode;
  onGroupModeChange?: (mode: UsageGroupMode) => void;
  selectedAccountKey?: string | null;
  onSelectedAccountKeyChange?: (key: string | null) => void;
  hostFilter: string;
  onHostFilterChange: (hostId: string) => void;
  providerFilter: string;
  onProviderFilterChange: (providerId: string) => void;
  activeAccountId?: string | null;
  offline?: boolean;
  connectionLost?: boolean;
  hostOriginExpired?: boolean;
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
  onRetryReport,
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
  groupMode: controlledGroupMode,
  onGroupModeChange,
  selectedAccountKey: controlledSelectedAccountKey,
  onSelectedAccountKeyChange,
  hostFilter,
  onHostFilterChange,
  providerFilter,
  onProviderFilterChange,
  activeAccountId,
  offline = false,
  connectionLost = false,
  hostOriginExpired = false,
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
  const [internalGroupMode, setInternalGroupMode] = useState<UsageGroupMode>("provider");
  const [internalSelectedKey, setInternalSelectedKey] = useState<string | null>(null);
  const groupMode = controlledGroupMode ?? internalGroupMode;
  const setGroupMode = onGroupModeChange ?? setInternalGroupMode;
  const selectedAccountKey =
    controlledSelectedAccountKey !== undefined ? controlledSelectedAccountKey : internalSelectedKey;
  const setSelectedAccountKey = useCallback(
    (next: string | null) => {
      if (onSelectedAccountKeyChange) onSelectedAccountKeyChange(next);
      else setInternalSelectedKey(next);
    },
    [onSelectedAccountKeyChange],
  );
  const clockNow = useNow();
  const effectiveNow = nowMs ?? clockNow;
  const openMenuRef = useRef(openMenu);
  openMenuRef.current = openMenu;
  const selectedAccountKeyRef = useRef(selectedAccountKey);
  selectedAccountKeyRef.current = selectedAccountKey;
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
          } else if (selectedAccountKeyRef.current !== null) {
            setSelectedAccountKey(null);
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
    [bindRef, setSelectedAccountKey],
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

  const fallbackHostId = hosts[0]?.id ?? "local";
  const flatLimitAccounts = useMemo(() => flattenUsageLimitAccounts(groups), [groups]);
  const accountReport = useMemo(
    () =>
      report
        ? computeAccountReportGroups(report, providerDescriptors, {
            providerFilter,
            hostFilter,
            fallbackHostId,
            mode: tab === "tokens" ? "tokens" : "cost",
            lang,
          })
        : { cards: [], hasAttribution: false },
    [report, providerDescriptors, providerFilter, hostFilter, fallbackHostId, tab, lang],
  );
  const selectedLimitAccount = useMemo(() => {
    if (!selectedAccountKey) return null;
    return flatLimitAccounts.find((a) => a.key === selectedAccountKey) ?? null;
  }, [flatLimitAccounts, selectedAccountKey]);
  const selectedReportAccount = useMemo(() => {
    if (!selectedAccountKey) return null;
    const direct = accountReport.cards.find((c) => c.key === selectedAccountKey);
    if (direct) return direct;
    if (selectedLimitAccount) {
      return (
        accountReport.cards.find(
          (c) =>
            !c.isUnattributed &&
            c.provider === selectedLimitAccount.provider &&
            c.accountId === selectedLimitAccount.accountId,
        ) ?? null
      );
    }
    return null;
  }, [accountReport.cards, selectedAccountKey, selectedLimitAccount]);

  const disconnected = offline || connectionLost || hostOriginExpired;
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

  const groupModeSwitcher = (
    <fieldset
      aria-label={lang === "ko" ? "묶기 기준" : "Group by"}
      className="m-0 flex shrink-0 gap-1 rounded-[var(--r-md)] border-0 bg-[var(--sunk)] p-1"
    >
      <button
        type="button"
        aria-pressed={groupMode === "provider"}
        data-testid="usage-group-provider"
        onClick={() => setGroupMode("provider")}
        className={cn(
          "nara-focus-inset min-h-7 rounded-[var(--r-sm)] px-2.5 text-[length:var(--t-2xs)] font-medium whitespace-nowrap max-md:min-h-10",
          groupMode === "provider"
            ? "bg-[var(--card)] text-[var(--fg)] shadow-[var(--lift-1)] dark:bg-[var(--s3)] dark:shadow-none"
            : "text-[var(--fg3)] hover:text-[var(--fg)]",
        )}
      >
        {lang === "ko" ? "프로바이더별" : "By provider"}
      </button>
      <button
        type="button"
        aria-pressed={groupMode === "account"}
        data-testid="usage-group-account"
        onClick={() => setGroupMode("account")}
        className={cn(
          "nara-focus-inset min-h-7 rounded-[var(--r-sm)] px-2.5 text-[length:var(--t-2xs)] font-medium whitespace-nowrap max-md:min-h-10",
          groupMode === "account"
            ? "bg-[var(--card)] text-[var(--fg)] shadow-[var(--lift-1)] dark:bg-[var(--s3)] dark:shadow-none"
            : "text-[var(--fg3)] hover:text-[var(--fg)]",
        )}
      >
        {lang === "ko" ? "계정별" : "By account"}
      </button>
    </fieldset>
  );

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

  const staleBannerEl =
    !showConnectionNotice && staleTargets.length > 0 ? (
      <div
        role="status"
        data-testid="usage-stale-banner"
        className="mt-4 flex flex-wrap items-center gap-2 rounded-[var(--r-lg)] bg-[var(--ambs)] px-4 py-3 text-[length:var(--t-2xs)] text-[var(--amb)]"
      >
        <AlertTriangle className="size-4 shrink-0" aria-hidden="true" />
        <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
          {lang === "ko"
            ? `${staleTargets.join(", ")} 사용량을 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요.`
            : `Could not refresh usage for ${staleTargets.join(", ")}. Showing the last known values.`}
        </span>
        {onRefreshLimits && !offline && (
          <button
            type="button"
            data-testid="usage-stale-retry-btn"
            disabled={refreshing}
            onClick={onRefreshLimits}
            className="nara-focus-inset shrink-0 rounded-[var(--r-sm)] bg-[var(--card)] px-2.5 py-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] hover:bg-[var(--s2)] disabled:opacity-40"
          >
            {lang === "ko" ? "다시 시도" : "Retry"}
          </button>
        )}
      </div>
    ) : null;

  const renderLimitsBody = () => {
    const viewBar = (
      <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
        {groupModeSwitcher}
        {rangeControls}
      </div>
    );
    if (limitsLoading && groups.length === 0) {
      return (
        <div className="space-y-3 py-2" aria-busy="true" data-testid="usage-limits-loading">
          {viewBar}
          <div className="h-24 rounded-[var(--r-lg)] bg-[var(--s2)]" />
          <div className="h-24 rounded-[var(--r-lg)] bg-[var(--s2)]" />
        </div>
      );
    }
    if (limitsError && groups.length === 0) {
      return (
        <div>
          {viewBar}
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
        </div>
      );
    }
    if (groups.length === 0) {
      return (
        <div>
          {viewBar}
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
        </div>
      );
    }

    if (groupMode === "account") {
      return (
        <div className="space-y-2" data-testid="usage-limits-by-account">
          {viewBar}
          {flatLimitAccounts.map((account) => (
            <AccountLimitRowCard
              key={account.key}
              account={account}
              hostFiltered={Boolean(hostFilter)}
              onSelect={(key) => setSelectedAccountKey(key)}
              nowMs={effectiveNow}
              lang={lang}
            />
          ))}
        </div>
      );
    }

    return (
      <div className={cn(isMobile ? "space-y-3" : "space-y-6")}>
        {viewBar}
        {groups.map((group) => (
          <ProviderLimitGroup
            key={group.provider}
            group={group}
            hostFiltered={Boolean(hostFilter)}
            mobile={isMobile}
            expandedKeys={expandedKeys}
            onToggleAccount={toggleAccount}
            onSelectAccount={(key) => setSelectedAccountKey(key)}
            nowMs={effectiveNow}
            lang={lang}
            serverTimeZone={report?.timezone ?? null}
          />
        ))}
        {hasPaceTick && (
          <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {lang === "ko"
              ? "세로 눈금은 초기화까지 남은 시간이에요. 막대가 눈금보다 길면 여유가 있어요. 남은 시간 비율은 호출량이 아니며, 서로 다른 구간과 계정의 %는 더하지 않아요."
              : "The vertical tick marks remaining time until reset. Bars extending past the tick have headroom. Remaining time is not call quota, and percentages from different windows or accounts are never added."}
          </p>
        )}
      </div>
    );
  };

  const renderReportBody = (mode: "cost" | "tokens") => {
    const viewBar = (
      <div
        className={cn(
          "flex gap-2",
          isMobile && !isLandscape
            ? "flex-col items-stretch"
            : "flex-wrap items-center justify-between",
        )}
      >
        {groupModeSwitcher}
        {rangeControls}
      </div>
    );

    if (reportLoading && !report) {
      return (
        <div className="space-y-4">
          {viewBar}
          <div className="h-24 rounded-[var(--r-lg)] bg-[var(--s2)]" aria-busy="true" />
        </div>
      );
    }

    if (reportError && !report && !disconnected) {
      return (
        <div className="space-y-4">
          {viewBar}
          <div className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]">
            <p>
              {lang === "ko" ? "사용 기록을 불러오지 못했어요." : "Could not load usage report."}
            </p>
            {(onRetryReport || onRefreshLimits) && (
              <button
                type="button"
                data-testid="usage-report-retry-btn"
                onClick={onRetryReport ?? onRefreshLimits}
                className="nara-focus-inset mt-3 inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg)]"
              >
                {lang === "ko" ? "다시 불러오기" : "Retry"}
              </button>
            )}
          </div>
        </div>
      );
    }

    if (!report) {
      return (
        <div className="space-y-4">
          {viewBar}
          <p
            data-testid={`usage-${mode}-unavailable`}
            className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]"
          >
            {disconnected
              ? lang === "ko"
                ? "연결이 끊겨 사용 기록을 확인할 수 없어요."
                : "Cannot check usage report while disconnected."
              : lang === "ko"
                ? "아직 사용 기록을 받지 못했어요."
                : "Usage report has not been received yet."}
          </p>
        </div>
      );
    }

    const providerCards = computeProviderReportGroups(
      report,
      providerDescriptors,
      providerFilter,
      mode,
    );

    if (providerCards.length === 0 && accountReport.cards.length === 0) {
      return (
        <div className="space-y-4">
          {viewBar}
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
        {viewBar}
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

        {groupMode === "account" ? (
          !accountReport.hasAttribution ? (
            <p
              data-testid="usage-report-account-unavailable"
              className="rounded-[var(--r-lg)] bg-[var(--lift)] p-4 text-[length:var(--t-ui)] text-[var(--fg3)]"
            >
              {lang === "ko"
                ? "이 기록은 계정별 구분이 없어 프로바이더 합계만 표시해요."
                : "Account attribution is unavailable for these records."}
            </p>
          ) : (
            <div
              className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,280px),1fr))] gap-2"
              data-testid="usage-report-by-account"
            >
              {accountReport.cards.map((card) => {
                const cardUnpriced = isSeriesUnpriced(card);
                const idHint = card.isUnattributed ? null : maskAccountIdHint(card.accountId);
                return (
                  <button
                    key={card.key}
                    type="button"
                    data-testid="usage-report-account-card"
                    data-account-id={card.accountId}
                    disabled={card.isUnattributed}
                    onClick={() => {
                      if (!card.isUnattributed) setSelectedAccountKey(card.key);
                    }}
                    className="nara-focus-inset min-w-0 rounded-[var(--r-lg)] bg-[var(--lift)] px-4 pt-3 pb-4 text-left hover:bg-[var(--s2)] disabled:cursor-default disabled:hover:bg-[var(--lift)]"
                  >
                    <div className="flex items-center gap-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                      <ProviderMark provider={card.provider} className="size-5 shrink-0" />
                      <span className="min-w-0 flex-1 truncate">{card.accountLabel}</span>
                      {idHint && (
                        <span className="shrink-0 text-[var(--fg3)] tabular-nums">{idHint}</span>
                      )}
                    </div>
                    <div className="mt-1 mb-2 flex items-baseline justify-between gap-2">
                      <strong className="text-[length:var(--t-hero)] font-semibold leading-[1.35] tracking-[-0.02em] text-[var(--fg)] tabular-nums">
                        {mode === "tokens"
                          ? formatCompactTokens(card.tokens, lang)
                          : cardUnpriced
                            ? unpricedShortLabel
                            : money(card.costUsd, card.estimatedCostUsd > 0)}
                      </strong>
                      <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                        {card.providerDisplayName}
                      </span>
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
                    {card.isUnattributed && (
                      <p className="mt-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {lang === "ko"
                          ? "계정이 확인되지 않은 기록이라 임의로 나누지 않았어요."
                          : "Not split across accounts because account identity is missing."}
                      </p>
                    )}
                  </button>
                );
              })}
            </div>
          )
        ) : (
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
        )}

        {groupMode === "provider" && !providerFilter && (report.series.model ?? []).length > 0 && (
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
              data-state={hostOriginExpired ? "reauth-required" : undefined}
              className="mb-4 flex items-center gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              <span className="min-w-0 flex-1">
                {hostOriginExpired
                  ? lang === "ko"
                    ? koShell["hostReconnect.expired"]
                    : enShell["hostReconnect.expired"]
                  : offline && !retryingConnection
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
              {offline && !hostOriginExpired && onRetryConnection && (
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

          {selectedAccountKey && (selectedLimitAccount || selectedReportAccount) ? (
            <AccountDetailView
              account={selectedLimitAccount}
              reportCard={selectedReportAccount}
              reportLoading={reportLoading}
              reportError={reportError}
              reportMissing={!report}
              disconnected={disconnected}
              mode={tab === "tokens" ? "tokens" : "cost"}
              rangeControls={rangeControls}
              mobile={isMobile}
              nowMs={effectiveNow}
              lang={lang}
              serverTimeZone={report?.timezone ?? null}
              onBack={() => setSelectedAccountKey(null)}
              onRetryReport={onRetryReport ?? onRefreshLimits}
              onNavigateSettings={onNavigate ? () => onNavigate("/settings/providers") : undefined}
            />
          ) : tab === "limits" ? (
            renderLimitsBody()
          ) : (
            renderReportBody(tab)
          )}

          {staleBannerEl}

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
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const connectionLost = useLiveConnectionLost();
  const disconnected = offline || connectionLost || hostOriginExpired;
  const hostName = useConnectionStore((s) => s.hostResources?.hostName?.trim());
  const providers = useCachedProviders() ?? [];
  const [tab, setTab] = useState<UsageOverlayTab>("limits");
  const [range, setRange] = useState<UsageOverlayRange>("week");
  const [groupMode, setGroupMode] = useState<UsageGroupMode>("provider");
  const [selectedAccountKey, setSelectedAccountKey] = useState<string | null>(null);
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

  const serverHostId = limitsQuery.data?.hostId ?? null;
  const localHostId = serverHostId ?? "local";
  const localHostName =
    hostName ||
    (lang === "ko"
      ? isMacPlatform()
        ? "이 Mac"
        : "이 컴퓨터"
      : isMacPlatform()
        ? "This Mac"
        : "This computer");

  const todayKey = localToday(new Date(nowMs));
  const dates = useMemo(
    () => formatUsageRangeDates(range, new Date(`${todayKey}T12:00:00`)),
    [range, todayKey],
  );
  const reportHostIdFilter =
    hostFilter && (serverHostId !== null || hostFilter !== localHostId) ? hostFilter : undefined;
  const reportQuery = useUsageReport(
    open && (tab !== "limits" || selectedAccountKey !== null)
      ? {
          from: dates.from,
          to: dates.to,
          tzOffsetMinutes: localTzOffsetMinutes(),
          ...(reportHostIdFilter ? { hostId: reportHostIdFilter } : {}),
          ...(providerFilter ? { provider: providerFilter } : {}),
        }
      : null,
    !disconnected,
  );

  const hosts = useMemo<UsageHostOption[]>(
    () => [{ id: localHostId, name: localHostName, isLocal: true, offline }],
    [localHostId, localHostName, offline],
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
  }, [limitsQuery.data, localHostId, localHostName, offline]);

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
    if (
      hasCurrentRefreshError ||
      (limitsQuery.isError && limitsQuery.data) ||
      (reportQuery.isError && reportQuery.data)
    ) {
      return [localHostName];
    }
    return [];
  }, [
    hasCurrentRefreshError,
    limitsQuery.isError,
    limitsQuery.data,
    reportQuery.isError,
    reportQuery.data,
    localHostName,
  ]);

  const handleClose = useCallback(() => {
    setRefreshErrorEpoch(null);
    setRefreshNotice(null);
    setSelectedAccountKey(null);
    resetRefresh();
    setStoreOpen(false);
    if (onUsageRoute) void navigate({ to: "/" });
  }, [navigate, onUsageRoute, resetRefresh, setStoreOpen]);

  const handleRetryReport = useCallback(() => {
    if (disconnected) return;
    void reportQuery.refetch();
  }, [disconnected, reportQuery]);

  const handleRetryConnection = useCallback(() => {
    if (checkingConnection || hostOriginExpired) return;
    setCheckingConnection(true);
    void probeHostHealth(client, queryClient).finally(() => {
      setCheckingConnection(false);
    });
  }, [checkingConnection, client, hostOriginExpired, queryClient]);

  const handleRefresh = useCallback(() => {
    if (disconnected) return;
    if (reportQuery.isError && (tab !== "limits" || selectedAccountKey !== null)) {
      void reportQuery.refetch();
    }
    if (refreshMutation.isPending) return;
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
  }, [
    disconnected,
    disconnectEpoch,
    refreshMutation,
    reportQuery,
    tab,
    selectedAccountKey,
    groups,
    lang,
    localHostName,
  ]);

  const handleNavigate = useCallback(
    (path: string) => {
      setRefreshErrorEpoch(null);
      setRefreshNotice(null);
      setSelectedAccountKey(null);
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
      onRetryReport={handleRetryReport}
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
      groupMode={groupMode}
      onGroupModeChange={setGroupMode}
      selectedAccountKey={selectedAccountKey}
      onSelectedAccountKeyChange={setSelectedAccountKey}
      hostFilter={hostFilter}
      onHostFilterChange={setHostFilter}
      providerFilter={providerFilter}
      onProviderFilterChange={setProviderFilter}
      offline={offline}
      connectionLost={connectionLost}
      hostOriginExpired={hostOriginExpired}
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
