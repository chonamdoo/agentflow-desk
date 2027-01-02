import type {
  BillingMode,
  QuotaOrigin,
  QuotaScope,
  RateLimitSummaryEntry,
  RateLimitsResponse,
  RateLimitWindow,
  UiLanguage,
  UsageAccountBucket,
  UsageCostStatus,
  UsageDailyAccountRow,
  UsageReport,
  UsageSeries,
  UsageTotals,
} from "@codeden/contracts";
import {
  areTokensUnknown,
  currentLimit,
  localToday,
  quotaHeading,
  remainingLimit,
  resolveProviderDisplayName,
  shiftDay,
} from "@/components/usage/format";
import { accountStatusKey } from "@/components/usage/summary-services";
import type { MessageKey } from "@/lib/i18n";
import { formatMeasuredClock, windowRemainingPercent } from "@/lib/usage-limit";

export type UsageOverlayTab = "limits" | "cost" | "tokens";
export type UsageOverlayRange = "day" | "week" | "month";
export type UsageGroupMode = "provider" | "account";
export type UsagePaceKind = "relaxed" | "steady" | "fast";

export interface SidebarUsageAlert {
  readonly kind: "warning" | "exhausted";
  readonly remainingPercent: number | null;
  readonly isSubOnePercent: boolean;
  readonly exhaustedCount: number;
  readonly warningCount: number;
}

export interface UsageHostOption {
  readonly id: string;
  readonly name: string;
  readonly isLocal?: boolean;
  readonly offline?: boolean;
  readonly lastObservedAt?: string | null;
}

export interface UsageProviderDescriptor {
  readonly id: string;
  readonly displayName?: string;
}

export interface UsageLimitRowView {
  readonly key: string;
  readonly windowId: string;
  readonly label: string;
  readonly remainingPercent: number | null;
  readonly usedPercent: number | null;
  readonly usedPercentDisplay: number | null;
  readonly lastRemainingPercent: number | null;
  readonly lastUsedPercent: number | null;
  readonly resetsAt: string | null;
  readonly windowMinutes: number | null;
  readonly remainingTimePercent: number | null;
  readonly paceKind: UsagePaceKind | null;
  readonly paceLabel: string | null;
  readonly quotaOrigin: QuotaOrigin;
  readonly quotaScope: QuotaScope;
  readonly sharedPoolId: string | null;
  readonly remainingIsZero: boolean | null;
  readonly isSubOnePercent: boolean;
  readonly isLow: boolean;
  readonly isLimited: boolean;
  readonly isExhausted: boolean;
  readonly isStale: boolean;
  readonly isExpired: boolean;
  readonly statusLabel: string | null;
  readonly measuredAt: string | null;
}

export interface UsageAccountGroupView {
  readonly key: string;
  readonly provider: string;
  readonly providerDisplayName: string;
  readonly accountId: string;
  readonly accountLabel: string;
  readonly displaySuffix: string | null;
  readonly hostId: string;
  readonly hostName: string;
  readonly billingInactive: boolean;
  readonly needsLogin: boolean;
  readonly stale: boolean;
  readonly unavailableReason: string | null;
  readonly statusLabel: string | null;
  readonly statusCritical: boolean;
  readonly measuredAt: string | null;
  readonly nextFetchAllowedAt: string | null;
  readonly quotaOrigin: QuotaOrigin;
  readonly quotaScope: QuotaScope;
  readonly sharedPoolId: string | null;
  readonly sharedAccountCount: number | null;
  readonly remainingIsZero: boolean | null;
  readonly isSubOnePercent: boolean;
  readonly isExhausted: boolean;
  readonly lowestRemainingPercent: number | null;
  readonly isLowestLow: boolean;
  readonly windows: readonly UsageLimitRowView[];
  readonly active: boolean;
}

export interface UsageProviderGroupView {
  readonly provider: string;
  readonly displayName: string;
  readonly billing: BillingMode;
  readonly unmeteredReason: string | null;
  readonly accounts: readonly UsageAccountGroupView[];
}

export interface UsageReportProviderCard {
  readonly key: string;
  readonly displayName: string;
  readonly costUsd: number;
  readonly estimatedCostUsd: number;
  readonly tokens: number;
  readonly unknownTokenTurns: number;
  readonly turns: number;
  readonly ratio: number;
  readonly models: readonly UsageSeries[];
}

export interface UsageAccountReportCard {
  readonly key: string;
  readonly hostId: string;
  readonly provider: string;
  readonly providerDisplayName: string;
  readonly accountId: string;
  readonly accountLabel: string;
  readonly accountSource: string | null;
  readonly isUnattributed: boolean;
  readonly costUsd: number;
  readonly estimatedCostUsd: number;
  readonly resolvedCostUsd: number | null;
  readonly costStatus: UsageCostStatus | null;
  readonly unpricedTurns: number;
  readonly tokens: number;
  readonly unknownTokenTurns: number;
  readonly inputTokens: number;
  readonly outputTokens: number;
  readonly cacheTokens: number;
  readonly turns: number;
  readonly ratio: number;
  readonly dailyDays: readonly string[];
  readonly dailyTokens: readonly number[];
  readonly dailyCostUsd: readonly number[];
}

export interface UsageAccountReportResult {
  readonly cards: readonly UsageAccountReportCard[];
  readonly hasAttribution: boolean;
}

export function buildAccountSelectionKey(
  hostId: string,
  provider: string,
  accountId: string,
): string {
  return `${hostId}::${provider}::${accountId}`;
}

export function maskAccountIdHint(accountId: string): string | null {
  const trimmed = accountId.trim();
  if (
    !trimmed ||
    trimmed.toLowerCase() === "default" ||
    trimmed.startsWith("default:") ||
    trimmed.startsWith("host:")
  ) {
    return null;
  }
  return trimmed.length > 8 ? `…${trimmed.slice(-6)}` : trimmed;
}

export function quotaOriginLabel(origin: QuotaOrigin, lang: UiLanguage = "ko"): string {
  if (lang === "ko") {
    if (origin === "measured") return "실측 한도";
    if (origin === "shared") return "공유 한도";
    if (origin === "stale") return "오래된 값";
    if (origin === "zero") return "소진됨";
    return "정보 없음";
  }
  if (origin === "measured") return "Measured";
  if (origin === "shared") return "Shared pool";
  if (origin === "stale") return "Stale";
  if (origin === "zero") return "Exhausted";
  return "Unknown";
}

export function quotaScopeLabel(scope: QuotaScope, lang: UiLanguage = "ko"): string {
  if (lang === "ko") {
    if (scope === "account") return "단독 계정";
    if (scope === "shared_host") return "호스트 공유 풀";
    if (scope === "shared_account_pool") return "동일 계정 공유 풀";
    return "범위 미확인";
  }
  if (scope === "account") return "Single account";
  if (scope === "shared_host") return "Host shared pool";
  if (scope === "shared_account_pool") return "Shared account pool";
  return "Scope unknown";
}

export function computeSidebarUsageAlert(
  data: RateLimitsResponse | undefined,
  nowMs: number,
): SidebarUsageAlert | null {
  if (!data) return null;
  const warnPercent = data.warnPercent ?? 85;
  const exhaustedKeys = new Set<string>();
  const warningKeys = new Set<string>();
  let worstWarningRemaining: number | null = null;
  let worstWarningSubOne = false;
  const windowAccounts = new Set<string>();

  for (const window of data.windows) {
    const accountKey = `${window.provider}::${window.accountId ?? ""}`;
    windowAccounts.add(accountKey);
    if (window.quotaOrigin === "unknown" || window.quotaOrigin === "stale") {
      if (window.status !== "limited" && window.status !== "restricted") continue;
    }
    if (!currentLimit(window, nowMs)) continue;
    const rem = remainingLimit(window);
    const isSubOne = rem === 0 && window.remainingIsZero === false;
    const isExhausted =
      window.status === "limited" ||
      window.status === "restricted" ||
      window.remainingIsZero === true ||
      window.quotaOrigin === "zero" ||
      (rem === 0 && window.remainingIsZero !== false);
    if (isExhausted) {
      exhaustedKeys.add(accountKey);
      continue;
    }
    const isWarn =
      window.status === "warning" || isSubOne || (rem !== null && isLowRemaining(rem, warnPercent));
    if (isWarn) {
      warningKeys.add(accountKey);
      if (worstWarningRemaining === null || (rem !== null && rem < worstWarningRemaining)) {
        worstWarningRemaining = rem;
        worstWarningSubOne = isSubOne;
      }
    }
  }

  for (const entry of data.summary?.entries ?? []) {
    const accountKey = `${entry.provider}::${entry.accountId}`;
    if (windowAccounts.has(accountKey)) continue;
    if (entry.resetsAt) {
      const resetMs = Date.parse(entry.resetsAt);
      if (Number.isFinite(resetMs) && resetMs <= nowMs) continue;
    }
    if (entry.state === "limited" || entry.state === "restricted" || entry.quotaOrigin === "zero") {
      exhaustedKeys.add(accountKey);
      continue;
    }
    if (entry.state !== "available") continue;
    if (entry.quotaOrigin === "unknown" || entry.quotaOrigin === "stale") continue;
    const rem = entry.limitingRemainingPercent ?? entry.remainingPercent;
    if (rem === null || rem === undefined || !Number.isFinite(rem)) continue;
    const rounded = Math.max(0, Math.min(100, Math.round(rem)));
    const isSubOne = (rem > 0 && rem < 1) || (rounded === 0 && entry.remainingIsZero === false);
    if (entry.remainingIsZero === true || (rem === 0 && entry.remainingIsZero !== false)) {
      exhaustedKeys.add(accountKey);
      continue;
    }
    if (isSubOne || isLowRemaining(rounded, warnPercent)) {
      warningKeys.add(accountKey);
      if (worstWarningRemaining === null || rounded < worstWarningRemaining) {
        worstWarningRemaining = rounded;
        worstWarningSubOne = isSubOne;
      }
    }
  }

  for (const key of exhaustedKeys) {
    warningKeys.delete(key);
  }
  const exhaustedCount = exhaustedKeys.size;
  const warningCount = warningKeys.size;

  if (exhaustedCount > 0) {
    return {
      kind: "exhausted",
      remainingPercent: 0,
      isSubOnePercent: false,
      exhaustedCount,
      warningCount,
    };
  }
  if (warningCount > 0) {
    return {
      kind: "warning",
      remainingPercent: worstWarningRemaining,
      isSubOnePercent: worstWarningSubOne,
      exhaustedCount: 0,
      warningCount,
    };
  }
  return null;
}

export function computeRemainingTimePercent(
  resetsAt: string | null | undefined,
  windowMinutes: number | null | undefined,
  nowMs: number,
): number | null {
  if (!resetsAt) return null;
  if (typeof windowMinutes !== "number" || !Number.isFinite(windowMinutes) || windowMinutes <= 0) {
    return null;
  }
  const resetMs = Date.parse(resetsAt);
  if (!Number.isFinite(resetMs)) return null;
  const remainingMs = resetMs - nowMs;
  if (remainingMs <= 0) return null;
  const windowMs = windowMinutes * 60_000;
  const ratio = Math.min(1, remainingMs / windowMs);
  return Math.round(ratio * 1000) / 10;
}

export function computePaceKind(
  remainingPercent: number | null | undefined,
  remainingTimePercent: number | null | undefined,
): UsagePaceKind | null {
  if (
    typeof remainingPercent !== "number" ||
    !Number.isFinite(remainingPercent) ||
    typeof remainingTimePercent !== "number" ||
    !Number.isFinite(remainingTimePercent)
  ) {
    return null;
  }
  const diff = remainingPercent - remainingTimePercent;
  if (diff > 5) return "relaxed";
  if (diff < -5) return "fast";
  return "steady";
}

export function paceLabelText(pace: UsagePaceKind | null, lang: UiLanguage = "ko"): string | null {
  if (!pace) return null;
  if (lang === "ko") {
    if (pace === "relaxed") return "여유 있음";
    if (pace === "fast") return "빠른 소진";
    return "적정 속도";
  }
  if (pace === "relaxed") return "Ahead";
  if (pace === "fast") return "Fast burn";
  return "On pace";
}

export function isLowRemaining(
  remainingPercent: number | null | undefined,
  warnPercent: number,
): boolean {
  if (typeof remainingPercent !== "number" || !Number.isFinite(remainingPercent)) {
    return false;
  }
  if (remainingPercent <= 0) return false;
  const warnRemaining = Math.max(0, Math.min(100, 100 - warnPercent));
  return remainingPercent <= warnRemaining;
}

function toLimitRowView(
  window: RateLimitWindow,
  warnPercent: number,
  nowMs: number,
  lang: UiLanguage,
): UsageLimitRowView {
  const rawRemainingPercent = windowRemainingPercent(window);
  const resetsAt = window.resetsAt ?? null;
  const windowMinutes =
    typeof window.windowMinutes === "number" &&
    Number.isFinite(window.windowMinutes) &&
    window.windowMinutes > 0
      ? window.windowMinutes
      : null;
  const resetsAtMs = resetsAt ? Date.parse(resetsAt) : Number.NaN;
  const isExpired = Boolean(
    window.status === "expired" || (Number.isFinite(resetsAtMs) && resetsAtMs <= nowMs),
  );
  const isStale = Boolean(
    window.stale ||
      window.status === "stale" ||
      window.status === "expired" ||
      window.quotaOrigin === "stale",
  );
  const hideLiveReading = isStale || isExpired;
  const remainingPercent = hideLiveReading ? null : rawRemainingPercent;
  const remainingTimePercent =
    remainingPercent !== null ? computeRemainingTimePercent(resetsAt, windowMinutes, nowMs) : null;
  const paceKind = computePaceKind(remainingPercent, remainingTimePercent);
  const isLimited =
    !hideLiveReading && (window.status === "limited" || window.status === "restricted");
  const remainingIsZero = window.remainingIsZero ?? null;
  const subOneReading =
    rawRemainingPercent === 0 &&
    remainingIsZero === false &&
    window.status !== "limited" &&
    window.status !== "restricted" &&
    window.quotaOrigin !== "zero";
  const isSubOnePercent = !hideLiveReading && subOneReading;
  const isExhausted =
    !hideLiveReading &&
    (isLimited ||
      remainingIsZero === true ||
      window.quotaOrigin === "zero" ||
      (remainingPercent === 0 && remainingIsZero !== false));
  const usedPercentDisplay =
    remainingPercent !== null && !isSubOnePercent ? Math.max(0, 100 - remainingPercent) : null;
  const lastRemainingPercent = hideLiveReading && !subOneReading ? rawRemainingPercent : null;
  const lastUsedPercent =
    lastRemainingPercent !== null ? Math.max(0, 100 - lastRemainingPercent) : null;
  const quotaOrigin: QuotaOrigin =
    window.quotaOrigin ??
    (isStale ? "stale" : isExhausted ? "zero" : remainingPercent !== null ? "measured" : "unknown");
  const quotaScope: QuotaScope = window.quotaScope ?? "unknown";
  const statusLabel = isExpired
    ? lang === "ko"
      ? "초기화 후 미확인"
      : "Unknown after reset"
    : isStale
      ? lang === "ko"
        ? "오래된 값"
        : "Stale"
      : isLimited
        ? window.status === "restricted"
          ? lang === "ko"
            ? "사용 제한 중"
            : "Restricted"
          : lang === "ko"
            ? "한도 도달"
            : "Limit reached"
        : null;
  return {
    key: `${window.provider}:${window.accountId ?? ""}:${window.windowId}`,
    windowId: window.windowId,
    label: quotaHeading(window, lang),
    remainingPercent,
    usedPercent: window.usedPercent ?? null,
    usedPercentDisplay,
    lastRemainingPercent,
    lastUsedPercent,
    resetsAt,
    windowMinutes,
    remainingTimePercent,
    paceKind,
    paceLabel: paceLabelText(paceKind, lang),
    quotaOrigin,
    quotaScope,
    sharedPoolId: window.sharedPoolId ?? null,
    remainingIsZero,
    isSubOnePercent,
    isLow: !hideLiveReading && (isLowRemaining(remainingPercent, warnPercent) || isSubOnePercent),
    isLimited,
    isExhausted,
    isStale,
    isExpired,
    statusLabel,
    measuredAt: window.usedPercent != null ? (window.usedPercentAt ?? null) : null,
  };
}

function pickLowestRemaining(rows: readonly UsageLimitRowView[]): number | null {
  const candidates = rows.filter((row) => !row.isStale && !row.isExpired);
  let lowest: number | null = null;
  for (const row of candidates) {
    if (row.remainingPercent === null) continue;
    if (lowest === null || row.remainingPercent < lowest) {
      lowest = row.remainingPercent;
    }
  }
  return lowest;
}

function statusKeyText(key: MessageKey, lang: UiLanguage): string {
  if (key === "subscriptions.login") {
    return lang === "ko" ? "로그인 필요" : "Sign in required";
  }
  if (key === "subscriptions.unmetered") {
    return lang === "ko"
      ? "한도가 없어요. 쓴 만큼만 잡혀요."
      : "No subscription limit for this provider.";
  }
  if (key === "subscriptions.stale") {
    return lang === "ko" ? "새 정보 대기 중" : "Awaiting new reading";
  }
  if (key === "subscriptions.limited") {
    return lang === "ko" ? "한도 도달" : "Limit reached";
  }
  if (key === "subscriptions.manualOnly") {
    return lang === "ko" ? "수동 새로고침 필요" : "Manual refresh required";
  }
  if (key === "subscriptions.notSupported") {
    return lang === "ko" ? "한도 조회 미지원" : "Limit check not supported";
  }
  if (key === "subscriptions.failed") {
    return lang === "ko" ? "지금은 사용량을 확인할 수 없어요." : "Usage unavailable";
  }
  return lang === "ko" ? "아직 몰라요" : "Unknown";
}

function resolveUnavailableReason(entry: RateLimitSummaryEntry, lang: UiLanguage): string {
  if (entry.state === "unmetered") return statusKeyText("subscriptions.unmetered", lang);
  const raw = entry.unavailableReason?.trim();
  if (raw === "auth_failed") return statusKeyText("subscriptions.login", lang);
  if (raw === "manual_only") return statusKeyText("subscriptions.manualOnly", lang);
  if (raw === "not_supported") return statusKeyText("subscriptions.notSupported", lang);
  if (raw === "fetch_failed") return statusKeyText("subscriptions.failed", lang);
  if (raw === "rate_limited") {
    return lang === "ko"
      ? "조회 빈도 제한으로 잠시 후 다시 확인할 수 있어요."
      : "Rate limited. Try again shortly.";
  }
  if (raw === "identity_unverified") {
    return lang === "ko"
      ? "계정 신원을 확인한 뒤 사용량을 확인할 수 있어요."
      : "Verify account identity to view usage.";
  }
  if (raw && !/^[a-z0-9_-]+$/.test(raw)) return raw;
  const key = accountStatusKey({
    id: entry.accountId,
    label: entry.accountLabel ?? entry.displayName,
    active: false,
    signedOut: entry.state === "needs_login",
    windows: [],
    entry,
  });
  return statusKeyText(key, lang);
}

function resolveAccountWorstStatus(
  rows: readonly UsageLimitRowView[],
  lowestRemainingPercent: number | null,
  stale: boolean,
  unavailableReason: string | null,
  lang: UiLanguage,
  entry: RateLimitSummaryEntry | undefined,
  isExhausted: boolean,
  hasWindows: boolean,
): { statusLabel: string | null; statusCritical: boolean } {
  const limitedRow = rows.find((r) => r.isLimited);
  if (
    limitedRow ||
    (!hasWindows && (entry?.state === "limited" || entry?.state === "restricted"))
  ) {
    return {
      statusLabel: limitedRow?.statusLabel ?? statusKeyText("subscriptions.limited", lang),
      statusCritical: true,
    };
  }
  if (entry?.state === "needs_login" || entry?.unavailableReason === "auth_failed") {
    return {
      statusLabel: statusKeyText("subscriptions.login", lang),
      statusCritical: true,
    };
  }
  if (lowestRemainingPercent !== null) {
    return {
      statusLabel: null,
      statusCritical: isExhausted,
    };
  }
  if (stale) {
    return {
      statusLabel: statusKeyText("subscriptions.stale", lang),
      statusCritical: false,
    };
  }
  return {
    statusLabel: unavailableReason ?? statusKeyText("subscriptions.unknown", lang),
    statusCritical: false,
  };
}

function inferAccountQuotaOrigin(
  entry: RateLimitSummaryEntry | undefined,
  rows: readonly UsageLimitRowView[],
  stale: boolean,
  isExhausted: boolean,
  hasWindows: boolean,
  hasFreshExhausted: boolean,
): QuotaOrigin {
  if (hasWindows && !hasFreshExhausted && entry?.quotaOrigin === "zero") {
    if (rows.some((r) => r.quotaOrigin === "shared")) return "shared";
    if (rows.some((r) => r.quotaOrigin === "measured")) return "measured";
    if (stale) return "stale";
    return "unknown";
  }
  if (entry?.quotaOrigin) return entry.quotaOrigin;
  if (rows.some((r) => r.quotaOrigin === "shared")) return "shared";
  if (isExhausted) return "zero";
  if (stale) return "stale";
  if (rows.some((r) => r.quotaOrigin === "measured")) return "measured";
  return "unknown";
}

function inferAccountQuotaScope(
  entry: RateLimitSummaryEntry | undefined,
  rows: readonly UsageLimitRowView[],
): QuotaScope {
  if (entry?.quotaScope) return entry.quotaScope;
  return rows.find((r) => r.quotaScope !== "unknown")?.quotaScope ?? "unknown";
}

function assignDuplicateDisplaySuffixes(
  accounts: UsageAccountGroupView[],
): UsageAccountGroupView[] {
  const counts = new Map<string, number>();
  for (const acc of accounts) {
    const labelKey = `${acc.provider}::${acc.accountLabel.trim().toLowerCase()}`;
    counts.set(labelKey, (counts.get(labelKey) ?? 0) + 1);
  }
  return accounts.map((acc) => {
    const labelKey = `${acc.provider}::${acc.accountLabel.trim().toLowerCase()}`;
    if ((counts.get(labelKey) ?? 0) > 1) {
      return { ...acc, displaySuffix: maskAccountIdHint(acc.accountId) };
    }
    return acc;
  });
}

function unavailableReasonText(entry: RateLimitSummaryEntry, lang: UiLanguage): string | null {
  if (entry.state !== "unmetered") return null;
  return resolveUnavailableReason(entry, lang);
}

export interface GroupUsageLimitsOptions {
  readonly hostId: string;
  readonly hostName: string;
  readonly hostOffline?: boolean;
  readonly hostFilter: string;
  readonly providerFilter: string;
  readonly activeAccountId?: string | null;
  readonly providers?: readonly UsageProviderDescriptor[];
  readonly nowMs: number;
  readonly lang?: UiLanguage;
}

export interface MultiHostLimitsInput {
  readonly hostId: string;
  readonly hostName: string;
  readonly hostOffline?: boolean;
  readonly data: RateLimitsResponse;
}

export function groupUsageLimitProviders(
  inputs: readonly MultiHostLimitsInput[],
  options: Omit<GroupUsageLimitsOptions, "hostId" | "hostName" | "hostOffline">,
): UsageProviderGroupView[] {
  const lang = options.lang ?? "ko";
  const providerOrder: string[] = [];
  const providerMap = new Map<
    string,
    {
      displayName: string;
      billing: BillingMode;
      unmeteredReason: string | null;
      accounts: UsageAccountGroupView[];
    }
  >();

  const ensureProvider = (provider: string, billing: BillingMode, displayName?: string) => {
    const existing = providerMap.get(provider);
    if (existing) {
      if (existing.billing === "unknown" && billing !== "unknown") {
        existing.billing = billing;
      }
      return existing;
    }
    const created = {
      displayName: displayName || resolveProviderDisplayName(provider, options.providers),
      billing,
      unmeteredReason: null,
      accounts: [],
    };
    providerOrder.push(provider);
    providerMap.set(provider, created);
    return created;
  };

  for (const input of inputs) {
    if (options.hostFilter && options.hostFilter !== input.hostId) continue;
    const { data, hostId, hostName, hostOffline } = input;
    const warnPercent = data.warnPercent ?? 85;
    const entries = data.summary?.entries ?? [];
    const windowsByAccount = new Map<string, RateLimitWindow[]>();

    for (const window of data.windows) {
      if (options.providerFilter && options.providerFilter !== window.provider) continue;
      const acctKey = `${window.provider}::${window.accountId ?? ""}`;
      const list = windowsByAccount.get(acctKey);
      if (list) list.push(window);
      else windowsByAccount.set(acctKey, [window]);
    }

    const handledAccounts = new Set<string>();

    for (const entry of entries) {
      if (options.providerFilter && options.providerFilter !== entry.provider) continue;
      const bucket = ensureProvider(
        entry.provider,
        data.billing[entry.provider] ?? "unknown",
        entry.displayName,
      );
      const acctKey = `${entry.provider}::${entry.accountId}`;
      handledAccounts.add(acctKey);
      const rawWindows = windowsByAccount.get(acctKey) ?? [];
      const rowViews = rawWindows.map((w) => toLimitRowView(w, warnPercent, options.nowMs, lang));
      if (entry.state === "unmetered" && rowViews.length === 0) {
        bucket.unmeteredReason = unavailableReasonText(entry, lang);
        continue;
      }
      const freshRows = rowViews.filter((r) => !r.isStale && !r.isExpired);
      const hasFreshExhausted = freshRows.some((r) => r.isExhausted);
      const lowestRemainingPercent = pickLowestRemaining(rowViews);
      const stale = Boolean(
        hostOffline ||
          entry.state === "stale" ||
          entry.state === "expired" ||
          entry.validity === "stale" ||
          entry.validity === "expired" ||
          rowViews.some((r) => r.isStale),
      );
      const accountLabel =
        entry.accountLabel?.trim() ||
        (entry.source === "host"
          ? lang === "ko"
            ? "내 계정"
            : "Host account"
          : entry.displayName);
      const needsLogin = entry.state === "needs_login" || entry.unavailableReason === "auth_failed";
      const unavailableReason =
        rowViews.length === 0 || needsLogin || entry.unavailableReason?.trim()
          ? resolveUnavailableReason(entry, lang)
          : null;
      const effectiveHostId = entry.hostId ?? data.hostId ?? hostId;
      const isSubOnePercent =
        !hasFreshExhausted &&
        (freshRows.some((r) => r.isSubOnePercent) ||
          (lowestRemainingPercent === 0 && entry.remainingIsZero === false));
      const isExhausted =
        rowViews.length === 0
          ? entry.state === "limited" ||
            entry.state === "restricted" ||
            entry.quotaOrigin === "zero" ||
            entry.remainingIsZero === true ||
            (lowestRemainingPercent === 0 && !isSubOnePercent)
          : hasFreshExhausted || (lowestRemainingPercent === 0 && !isSubOnePercent);
      const { statusLabel, statusCritical } = resolveAccountWorstStatus(
        freshRows,
        lowestRemainingPercent,
        stale,
        unavailableReason,
        lang,
        entry,
        isExhausted,
        rowViews.length > 0,
      );
      const quotaOrigin = inferAccountQuotaOrigin(
        entry,
        freshRows,
        stale,
        isExhausted,
        rowViews.length > 0,
        hasFreshExhausted,
      );
      const quotaScope = inferAccountQuotaScope(entry, rowViews);
      const sharedPoolId =
        entry.sharedPoolId ?? rowViews.find((r) => r.sharedPoolId)?.sharedPoolId ?? null;
      bucket.accounts.push({
        key: buildAccountSelectionKey(effectiveHostId, entry.provider, entry.accountId),
        provider: entry.provider,
        providerDisplayName: bucket.displayName,
        accountId: entry.accountId,
        accountLabel,
        displaySuffix: null,
        hostId: effectiveHostId,
        hostName,
        billingInactive: entry.state === "billing_inactive",
        needsLogin,
        stale,
        unavailableReason,
        statusLabel,
        statusCritical,
        measuredAt: rowViews[0]?.measuredAt ?? null,
        nextFetchAllowedAt: entry.nextFetchAllowedAt ?? null,
        quotaOrigin,
        quotaScope,
        sharedPoolId,
        sharedAccountCount: entry.sharedAccountCount ?? null,
        remainingIsZero: entry.remainingIsZero ?? null,
        isSubOnePercent,
        isExhausted,
        lowestRemainingPercent,
        isLowestLow: isLowRemaining(lowestRemainingPercent, warnPercent) || isSubOnePercent,
        windows: rowViews,
        active: Boolean(options.activeAccountId && options.activeAccountId === entry.accountId),
      });
    }

    for (const [acctKey, rawWindows] of windowsByAccount.entries()) {
      if (handledAccounts.has(acctKey)) continue;
      const first = rawWindows[0];
      if (!first) continue;
      const bucket = ensureProvider(first.provider, data.billing[first.provider] ?? "unknown");
      const rowViews = rawWindows.map((w) => toLimitRowView(w, warnPercent, options.nowMs, lang));
      const freshRows = rowViews.filter((r) => !r.isStale && !r.isExpired);
      const hasFreshExhausted = freshRows.some((r) => r.isExhausted);
      const lowestRemainingPercent = pickLowestRemaining(rowViews);
      const accountId = first.accountId ?? "";
      const accountLabel =
        first.accountLabel?.trim() ||
        (accountId && !accountId.startsWith("default:")
          ? accountId
          : lang === "ko"
            ? "내 계정"
            : "Account");
      const stale = Boolean(hostOffline || rowViews.some((r) => r.isStale));
      const effectiveHostId = first.hostId ?? data.hostId ?? hostId;
      const isSubOnePercent = !hasFreshExhausted && freshRows.some((r) => r.isSubOnePercent);
      const isExhausted = hasFreshExhausted || (lowestRemainingPercent === 0 && !isSubOnePercent);
      const { statusLabel, statusCritical } = resolveAccountWorstStatus(
        freshRows,
        lowestRemainingPercent,
        stale,
        null,
        lang,
        undefined,
        isExhausted,
        rowViews.length > 0,
      );
      const quotaOrigin = inferAccountQuotaOrigin(
        undefined,
        freshRows,
        stale,
        isExhausted,
        rowViews.length > 0,
        hasFreshExhausted,
      );
      const quotaScope = inferAccountQuotaScope(undefined, rowViews);
      const sharedPoolId = rowViews.find((r) => r.sharedPoolId)?.sharedPoolId ?? null;
      bucket.accounts.push({
        key: buildAccountSelectionKey(effectiveHostId, first.provider, accountId),
        provider: first.provider,
        providerDisplayName: bucket.displayName,
        accountId,
        accountLabel,
        displaySuffix: null,
        hostId: effectiveHostId,
        hostName,
        billingInactive: false,
        needsLogin: false,
        stale,
        unavailableReason: null,
        statusLabel,
        statusCritical,
        measuredAt: rowViews[0]?.measuredAt ?? null,
        nextFetchAllowedAt: null,
        quotaOrigin,
        quotaScope,
        sharedPoolId,
        sharedAccountCount: null,
        remainingIsZero: rowViews.find((r) => r.remainingIsZero !== null)?.remainingIsZero ?? null,
        isSubOnePercent,
        isExhausted,
        lowestRemainingPercent,
        isLowestLow: isLowRemaining(lowestRemainingPercent, warnPercent) || isSubOnePercent,
        windows: rowViews,
        active: Boolean(options.activeAccountId && options.activeAccountId === accountId),
      });
    }
  }

  return providerOrder
    .map((provider): UsageProviderGroupView | null => {
      const bucket = providerMap.get(provider);
      if (!bucket) return null;
      const sorted = [...bucket.accounts].sort((a, b) => Number(b.active) - Number(a.active));
      const accounts = assignDuplicateDisplaySuffixes(sorted);
      if (accounts.length === 0 && !bucket.unmeteredReason) return null;
      return {
        provider,
        displayName: bucket.displayName,
        billing: bucket.billing,
        unmeteredReason: bucket.unmeteredReason,
        accounts,
      };
    })
    .filter((entry): entry is UsageProviderGroupView => entry !== null);
}

export function flattenUsageLimitAccounts(
  groups: readonly UsageProviderGroupView[],
): UsageAccountGroupView[] {
  const flat = groups.flatMap((g) => g.accounts);
  return assignDuplicateDisplaySuffixes(flat).sort((a, b) => {
    const activeDiff = Number(b.active) - Number(a.active);
    if (activeDiff !== 0) return activeDiff;
    const exhDiff = Number(b.isExhausted) - Number(a.isExhausted);
    if (exhDiff !== 0) return exhDiff;
    const lowDiff = Number(b.isLowestLow) - Number(a.isLowestLow);
    if (lowDiff !== 0) return lowDiff;
    const provDiff = a.providerDisplayName.localeCompare(b.providerDisplayName);
    if (provDiff !== 0) return provDiff;
    return a.accountLabel.localeCompare(b.accountLabel) || a.accountId.localeCompare(b.accountId);
  });
}

export function collectStaleUsageTargets(
  groups: readonly UsageProviderGroupView[],
  offline: boolean,
  extraFailedTargets: readonly string[] = [],
): string[] {
  if (offline) return [];
  const seen = new Set<string>();
  const targets: string[] = [];
  const add = (label: string) => {
    const trimmed = label.trim();
    if (!trimmed || seen.has(trimmed)) return;
    seen.add(trimmed);
    targets.push(trimmed);
  };
  for (const label of extraFailedTargets) {
    add(label);
  }
  for (const group of groups) {
    for (const account of group.accounts) {
      if (account.stale && !account.billingInactive) {
        add(account.hostName || group.displayName);
      }
    }
  }
  return targets;
}

export function buildUsageProviderOptions(
  inputs: readonly MultiHostLimitsInput[],
  report: UsageReport | undefined,
  providers: readonly UsageProviderDescriptor[],
): UsageProviderDescriptor[] {
  const seen = new Set<string>();
  const list: UsageProviderDescriptor[] = [];
  const push = (id: string, displayName?: string) => {
    const trimmed = id.trim();
    if (!trimmed || seen.has(trimmed)) return;
    seen.add(trimmed);
    list.push({
      id: trimmed,
      displayName: displayName || resolveProviderDisplayName(trimmed, providers),
    });
  };
  for (const p of providers) {
    push(p.id, p.displayName);
  }
  for (const input of inputs) {
    for (const entry of input.data.summary?.entries ?? []) {
      push(entry.provider, entry.displayName);
    }
    for (const window of input.data.windows) {
      push(window.provider);
    }
  }
  for (const s of report?.series.provider ?? []) {
    push(s.key, s.label);
  }
  return list;
}

export function formatUsageRangeDates(
  range: UsageOverlayRange,
  now = new Date(),
): { from: string; to: string } {
  const to = localToday(now);
  if (range === "day") return { from: to, to };
  if (range === "week") return { from: shiftDay(to, -6), to };
  return { from: `${to.slice(0, 8)}01`, to };
}

export function formatCompactTokens(n: number, lang: UiLanguage = "ko"): string {
  if (lang === "ko") {
    if (n < 10_000) return Math.round(n).toLocaleString("ko-KR");
    const man = n / 10_000;
    const digits = n < 1_000_000 ? 1 : 0;
    return `${man.toFixed(digits).replace(/\.0$/, "")}만`;
  }
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)}B`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(n >= 1e7 ? 0 : 1)}M`;
  if (n >= 1e3) return `${Math.round(n / 1e3)}k`;
  return String(Math.round(n));
}

export function formatCompactTokensOrUnknown(
  count: number,
  unknownTokenTurns: number,
  lang: UiLanguage,
): string {
  if (areTokensUnknown(count, unknownTokenTurns)) return lang === "ko" ? "모름" : "Unknown";
  return formatCompactTokens(count, lang);
}

export function isAllUsageUnpriced(totals: UsageTotals): boolean {
  if (totals.costStatus === "unknown") return true;
  return (
    (totals.resolvedCostUsd === null || totals.resolvedCostUsd === undefined) &&
    totals.costUsd === 0 &&
    totals.unpricedTurns > 0
  );
}

export function computeTokenBreakdown(totals: UsageTotals) {
  return {
    input: totals.inputTokens,
    output: totals.displayOutputTokens,
    cache: totals.cacheReadTokens + totals.cacheWriteTokens,
  };
}

export function computeProviderReportGroups(
  report: UsageReport,
  providers: readonly UsageProviderDescriptor[],
  providerFilter: string,
  mode: "cost" | "tokens" = "cost",
): UsageReportProviderCard[] {
  const providerSeries = (report.series.provider ?? []).filter(
    (s) => !providerFilter || s.key === providerFilter,
  );
  const totalCost = providerSeries.reduce((sum, s) => sum + s.costUsd, 0);
  const totalTokens = providerSeries.reduce((sum, s) => sum + s.tokens, 0);
  const models = report.series.model ?? [];

  return providerSeries.map((entry) => ({
    key: entry.key,
    displayName: entry.label || resolveProviderDisplayName(entry.key, providers),
    costUsd: entry.costUsd,
    estimatedCostUsd: entry.estimatedCostUsd,
    tokens: entry.tokens,
    unknownTokenTurns: entry.unknownTokenTurns,
    turns: entry.turns,
    ratio:
      mode === "tokens"
        ? totalTokens > 0
          ? entry.tokens / totalTokens
          : 0
        : totalCost > 0
          ? entry.costUsd / totalCost
          : 0,
    models: providerFilter ? models : [],
  }));
}

export function computeAccountReportGroups(
  report: UsageReport,
  providers: readonly UsageProviderDescriptor[],
  options: {
    providerFilter: string;
    hostFilter: string;
    fallbackHostId: string;
    mode: "cost" | "tokens";
    lang: UiLanguage;
  },
): UsageAccountReportResult {
  const { providerFilter, hostFilter, fallbackHostId, mode, lang } = options;
  const days = report.days;
  const dailyMap = new Map<string, UsageDailyAccountRow[]>();
  for (const row of report.dailyByAccount ?? []) {
    if (providerFilter && row.provider !== providerFilter) continue;
    const h = row.hostId ?? report.hostId ?? fallbackHostId;
    if (hostFilter && h !== hostFilter) continue;
    const key = buildAccountSelectionKey(h, row.provider, row.accountId);
    const existing = dailyMap.get(key);
    if (existing) existing.push(row);
    else dailyMap.set(key, [row]);
  }

  const serverLabels = new Map((report.series.provider ?? []).map((s) => [s.key, s.label]));
  const providerName = (id: string) =>
    serverLabels.get(id) || resolveProviderDisplayName(id, providers);

  const cards: UsageAccountReportCard[] = [];
  const attributedByProvider = new Map<
    string,
    { tokens: number; costUsd: number; turns: number; unknownTokenTurns: number }
  >();
  let hasOtherHostEntries = false;

  const pushBucket = (bucket: UsageAccountBucket) => {
    if (providerFilter && bucket.provider !== providerFilter) return;
    const h = bucket.hostId ?? report.hostId ?? fallbackHostId;
    if (hostFilter && h !== hostFilter) {
      hasOtherHostEntries = true;
      return;
    }
    const key = buildAccountSelectionKey(h, bucket.provider, bucket.accountId);
    const dailyRows = dailyMap.get(key) ?? [];
    const byDay = new Map<string, UsageDailyAccountRow>();
    for (const r of dailyRows) byDay.set(r.date, r);
    const dailyTokens = days.map((d) => {
      const t = byDay.get(d)?.totals;
      return t ? t.totalTokens : 0;
    });
    const dailyCostUsd = days.map((d) => {
      const t = byDay.get(d)?.totals;
      return t ? (t.resolvedCostUsd ?? t.costUsd) : 0;
    });
    const tokens = bucket.totals.totalTokens;
    const prevAttr = attributedByProvider.get(bucket.provider) ?? {
      tokens: 0,
      costUsd: 0,
      turns: 0,
      unknownTokenTurns: 0,
    };
    attributedByProvider.set(bucket.provider, {
      tokens: prevAttr.tokens + tokens,
      costUsd: prevAttr.costUsd + bucket.totals.costUsd,
      turns: prevAttr.turns + bucket.totals.turns,
      unknownTokenTurns: prevAttr.unknownTokenTurns + bucket.totals.unknownTokenTurns,
    });
    const rawLabel = bucket.label.trim();
    const isInternal =
      !rawLabel ||
      rawLabel.toLowerCase() === "default" ||
      rawLabel.startsWith("default:") ||
      rawLabel.startsWith("host:");
    cards.push({
      key,
      hostId: h,
      provider: bucket.provider,
      providerDisplayName: providerName(bucket.provider),
      accountId: bucket.accountId,
      accountLabel: isInternal ? (lang === "ko" ? "내 계정" : "My account") : rawLabel,
      accountSource: bucket.accountSource ?? null,
      isUnattributed: false,
      costUsd: bucket.totals.costUsd,
      estimatedCostUsd: bucket.totals.estimatedCostUsd,
      resolvedCostUsd: bucket.totals.resolvedCostUsd ?? null,
      costStatus: bucket.totals.costStatus ?? null,
      unpricedTurns: bucket.totals.unpricedTurns,
      tokens,
      unknownTokenTurns: bucket.totals.unknownTokenTurns,
      inputTokens: bucket.totals.inputTokens,
      outputTokens: bucket.totals.displayOutputTokens,
      cacheTokens: bucket.totals.cacheReadTokens + bucket.totals.cacheWriteTokens,
      turns: bucket.totals.turns,
      ratio: 0,
      dailyDays: days,
      dailyTokens,
      dailyCostUsd,
    });
  };

  if ((report.byAccount ?? []).length > 0) {
    for (const bucket of report.byAccount ?? []) pushBucket(bucket);
  } else if ((report.accountSeries ?? []).length > 0) {
    for (const s of report.accountSeries ?? []) {
      const provider = s.provider ?? s.key.split(":")[0] ?? "";
      if (providerFilter && provider !== providerFilter) continue;
      const h = report.hostId ?? fallbackHostId;
      if (hostFilter && h !== hostFilter) {
        hasOtherHostEntries = true;
        continue;
      }
      const accountId = s.accountId ?? s.key;
      const key = buildAccountSelectionKey(h, provider, accountId);
      const prevAttr = attributedByProvider.get(provider) ?? {
        tokens: 0,
        costUsd: 0,
        turns: 0,
        unknownTokenTurns: 0,
      };
      attributedByProvider.set(provider, {
        tokens: prevAttr.tokens + s.tokens,
        costUsd: prevAttr.costUsd + s.costUsd,
        turns: prevAttr.turns + s.turns,
        unknownTokenTurns: prevAttr.unknownTokenTurns + s.unknownTokenTurns,
      });
      const rawLabel = s.label.trim();
      const isInternal =
        !rawLabel ||
        rawLabel.toLowerCase() === "default" ||
        rawLabel.startsWith("default:") ||
        rawLabel.startsWith("host:");
      cards.push({
        key,
        hostId: h,
        provider,
        providerDisplayName: providerName(provider),
        accountId,
        accountLabel: isInternal ? (lang === "ko" ? "내 계정" : "My account") : rawLabel,
        accountSource: s.accountSource ?? null,
        isUnattributed: false,
        costUsd: s.costUsd,
        estimatedCostUsd: s.estimatedCostUsd,
        resolvedCostUsd: s.resolvedCostUsd ?? null,
        costStatus: s.costStatus ?? null,
        unpricedTurns: s.unpricedTurns ?? 0,
        tokens: s.tokens,
        unknownTokenTurns: s.unknownTokenTurns,
        inputTokens: 0,
        outputTokens: 0,
        cacheTokens: 0,
        turns: s.turns,
        ratio: 0,
        dailyDays: days,
        dailyTokens: s.dailyTokens,
        dailyCostUsd: s.dailyCostUsd,
      });
    }
  }

  const hasAttribution = cards.length > 0;
  const canSubtractProviderTotals =
    hasAttribution &&
    (!hostFilter || (!hasOtherHostEntries && (!report.hostId || report.hostId === hostFilter)));
  if (canSubtractProviderTotals) {
    for (const pSeries of report.series.provider ?? []) {
      if (providerFilter && pSeries.key !== providerFilter) continue;
      const attr = attributedByProvider.get(pSeries.key) ?? {
        tokens: 0,
        costUsd: 0,
        turns: 0,
        unknownTokenTurns: 0,
      };
      const diffTokens = Math.max(0, pSeries.tokens - attr.tokens);
      const diffTurns = Math.max(0, pSeries.turns - attr.turns);
      const diffCost = Math.max(0, pSeries.costUsd - attr.costUsd);
      if (diffTokens > 0 || diffTurns > 0) {
        const h = report.hostId ?? fallbackHostId;
        const isDiffUnpriced =
          diffCost <= 0 &&
          (pSeries.costStatus === "unknown" ||
            pSeries.costStatus === "partial" ||
            (pSeries.unpricedTurns ?? 0) > 0);
        cards.push({
          key: buildAccountSelectionKey(h, pSeries.key, "__unattributed__"),
          hostId: h,
          provider: pSeries.key,
          providerDisplayName: providerName(pSeries.key),
          accountId: "__unattributed__",
          accountLabel: lang === "ko" ? "계정 미확인" : "Unattributed",
          accountSource: null,
          isUnattributed: true,
          costUsd: diffCost,
          estimatedCostUsd: 0,
          resolvedCostUsd: isDiffUnpriced ? null : diffCost,
          costStatus: isDiffUnpriced ? "unknown" : null,
          unpricedTurns: isDiffUnpriced ? Math.max(1, diffTurns) : 0,
          tokens: diffTokens,
          unknownTokenTurns: Math.max(0, pSeries.unknownTokenTurns - attr.unknownTokenTurns),
          inputTokens: 0,
          outputTokens: 0,
          cacheTokens: 0,
          turns: diffTurns,
          ratio: 0,
          dailyDays: [],
          dailyTokens: [],
          dailyCostUsd: [],
        });
      }
    }
  }

  const totalCost = cards.reduce((sum, c) => sum + c.costUsd, 0);
  const totalTokens = cards.reduce((sum, c) => sum + c.tokens, 0);
  const withRatio = cards.map((card) => ({
    ...card,
    ratio:
      mode === "tokens"
        ? totalTokens > 0
          ? card.tokens / totalTokens
          : 0
        : totalCost > 0
          ? card.costUsd / totalCost
          : 0,
  }));
  return { cards: withRatio, hasAttribution };
}

export function computeEarliestCooldownSeconds(
  groups: readonly UsageProviderGroupView[],
  nowMs: number,
): number | null {
  let minSeconds: number | null = null;
  let hasAny = false;
  for (const group of groups) {
    for (const account of group.accounts) {
      if (account.billingInactive) continue;
      hasAny = true;
      const allowedAt = account.nextFetchAllowedAt ? Date.parse(account.nextFetchAllowedAt) : 0;
      const remainingMs = Number.isFinite(allowedAt) ? allowedAt - nowMs : 0;
      if (remainingMs <= 0) return 0;
      const secs = Math.ceil(remainingMs / 1000);
      if (minSeconds === null || secs < minSeconds) {
        minSeconds = secs;
      }
    }
  }
  return hasAny ? minSeconds : null;
}

export function formatShortClock(
  iso: string | null | undefined,
  lang: UiLanguage = "ko",
  nowMs?: number,
  timeZone?: string,
): string {
  return formatMeasuredClock(iso, lang, nowMs, timeZone);
}
