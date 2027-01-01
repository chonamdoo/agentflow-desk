import type {
  BillingMode,
  RateLimitWindow,
  SubagentCost,
  UiLanguage,
  UsageTotals,
} from "@codeden/contracts";
import { t } from "@/lib/i18n";

/** "$3.20", "$0.042", "$1,284"; estimates read "≈ $3.20". */
export function money(n: number, estimated = false): string {
  const digits = n === 0 ? 2 : n < 0.1 ? 3 : n < 1000 ? 2 : 0;
  const text = new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: "USD",
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(n);
  return estimated && n > 0 ? `≈ ${text}` : text;
}

export function nullableCostText(
  costUsd: number | null,
  knownCostUsd: number,
  estimatedCostUsd = 0,
): string {
  if (costUsd === null) {
    if (knownCostUsd > 0) {
      return t("usage.cost.unpricedKnown", { known: money(knownCostUsd, estimatedCostUsd > 0) });
    }
    return t("ambient.todayCostUnknown");
  }
  return money(costUsd, estimatedCostUsd > 0);
}

/** "12.4M", "860k", "42". */
export function tokens(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)}B`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(n >= 1e7 ? 0 : 1)}M`;
  if (n >= 1e3) return `${Math.round(n / 1e3)}k`;
  return String(Math.round(n));
}

/** "64%", "<1%" for small non-zero shares, "—" when unknown. */
export function percent(fraction: number | null): string {
  if (fraction === null || Number.isNaN(fraction)) return "—";
  const p = fraction * 100;
  if (p > 0 && p < 1) return "<1%";
  return `${Math.round(p)}%`;
}

export function resolveTotalsTokens(t: UsageTotals): number {
  return t.totalTokens ?? t.inputTokens + t.outputTokens + t.cacheReadTokens + t.cacheWriteTokens;
}

export function resolveOutputTokens(t: UsageTotals): number {
  const otherTokens = t.inputTokens + t.cacheReadTokens + t.cacheWriteTokens;
  return Math.max(t.outputTokens, resolveTotalsTokens(t) - otherTokens);
}

/** A subagent card's cost figure, "≈ $0.42" for estimates; null when nothing could be priced. */
export function subagentCostText(cost: SubagentCost | undefined): string | null {
  if (!cost || cost.costSource === "unpriced") return null;
  return money(cost.costUsd, cost.costSource === "estimated");
}

/** What kind of figure a subagent's cost is, labelled like the session's (§12.6). */
function subagentCostHeading(cost: SubagentCost, billing: BillingMode): string {
  const unpriced = cost.models.filter((m) => m.costSource === "unpriced").map((m) => m.model);
  if (cost.costSource === "unpriced") {
    return t("usage.cost.notPricedModels", { models: unpriced.join(", ") });
  }
  const kind = t(
    billing === "subscription" ? "usage.cost.apiEquivalent" : "usage.cost.subagentCost",
  );
  const label =
    cost.costSource === "estimated" ? t("usage.cost.estimatedNote", { label: kind }) : kind;
  return unpriced.length > 0
    ? t("usage.cost.notPricedInline", { label, models: unpriced.join(", ") })
    : label;
}

/**
 * Tooltip lines for a subagent's cost: what kind of figure it is, then one line per model,
 * "Haiku 5.5: ≈ $0.012 · 1k input · 300 output · 40k cache reads · 15k cache writes".
 */
export function subagentCostLines(cost: SubagentCost | undefined, billing: BillingMode): string[] {
  if (!cost) return [];
  return [
    subagentCostHeading(cost, billing),
    ...cost.models.map((m) => {
      const price =
        m.costSource === "unpriced"
          ? t("usage.cost.notPricedLower")
          : money(m.costUsd, m.costSource === "estimated");
      return [
        `${m.label ?? m.model}: ${price}`,
        t("usage.cost.inputTokens", { count: tokens(m.inputTokens) }),
        t("usage.cost.outputTokens", { count: tokens(m.outputTokens) }),
        t("usage.cost.cacheReads", { count: tokens(m.cacheReadTokens) }),
        t("usage.cost.cacheWrites", { count: tokens(m.cacheWriteTokens) }),
      ].join(" · ");
    }),
  ];
}

/** Change against the previous period: "+12%", "−4%", or null when there is no baseline. */
export function trend(current: number, previous: number): { text: string; up: boolean } | null {
  if (previous <= 0) return null;
  const change = (current - previous) / previous;
  if (Math.abs(change) < 0.005) return { text: "±0%", up: false };
  return {
    text: `${change > 0 ? "+" : "−"}${Math.round(Math.abs(change) * 100)}%`,
    up: change > 0,
  };
}

/** True when any provider in view is a subscription login (costs are API-equivalent). */
export function isApiEquivalent(billing: Record<string, BillingMode>): boolean {
  return Object.values(billing).some((b) => b === "subscription");
}

/** "Nov 7" for a YYYY-MM-DD day. */
export function shortDay(day: string): string {
  return new Date(`${day}T12:00:00Z`).toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    timeZone: "UTC",
  });
}

/** "Fri, Nov 7". */
export function longDay(day: string): string {
  return new Date(`${day}T12:00:00Z`).toLocaleDateString("en-US", {
    weekday: "short",
    month: "short",
    day: "numeric",
    timeZone: "UTC",
  });
}

/** Today's local date as YYYY-MM-DD. */
export function localToday(now = new Date()): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function localTzOffsetMinutes(now = new Date()): number {
  const offset = -now.getTimezoneOffset();
  if (!Number.isFinite(offset)) return 0;
  return Math.max(-840, Math.min(840, Math.trunc(offset)));
}

/** `day` moved by `n` calendar days. */
export function shiftDay(day: string, n: number): string {
  const d = new Date(`${day}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}

export const PROVIDER_NAMES: Record<string, string> = {
  opencode: "OpenCode",
  cursor: "Cursor",
  gemini: "Gemini CLI",
};

export function resolveProviderDisplayName(
  providerId: string,
  descriptors?: readonly { readonly id: string; readonly displayName?: string }[],
): string {
  const matched = descriptors?.find((p) => p.id === providerId)?.displayName;
  if (matched) return matched;
  return (
    (Object.hasOwn(PROVIDER_NAMES, providerId) ? PROVIDER_NAMES[providerId] : undefined) ??
    providerId
  );
}

export function isFiveHourWindow(windowId: string) {
  return ["5h", "five_hour", "5-hour"].includes(windowId.trim().toLowerCase());
}

export function quotaWindowPeriod(windowId: string, lang: UiLanguage, fallback?: string): string {
  const id = windowId.trim().toLowerCase();
  if (lang === "ko") {
    if (isFiveHourWindow(id)) return "5시간";
    if (["weekly", "seven_day", "7d"].includes(id)) return "주간";
    if (["weekly-opus", "seven_day_opus"].includes(id)) return "주간 (Opus)";
    if (["weekly-sonnet", "seven_day_sonnet"].includes(id)) return "주간 (Sonnet)";
    if (id === "daily" || id === "1d") return "일간";
    if (id === "account") return "계정";
    if (fallback?.trim().toLowerCase() === "weekly") return "주간";
    return fallback ?? windowId;
  }
  if (fallback !== undefined) return fallback;
  if (isFiveHourWindow(id)) return "5h";
  if (["weekly", "seven_day", "7d"].includes(id)) return "Weekly";
  if (["weekly-opus", "seven_day_opus"].includes(id)) return "Weekly (Opus)";
  if (["weekly-sonnet", "seven_day_sonnet"].includes(id)) return "Weekly (Sonnet)";
  if (id === "daily" || id === "1d") return "Daily";
  if (id === "account") return "Account";
  return windowId;
}

export function quotaPeriod(window: RateLimitWindow, lang: UiLanguage) {
  return quotaWindowPeriod(window.windowId, lang, window.label);
}

export function quotaHeading(window: RateLimitWindow, lang: UiLanguage) {
  const period = quotaPeriod(window, lang);
  return lang === "ko" ? period.replace(/^주간/, "이번 주") : period;
}

export function resetCountdown(resetsAt: string, lang: UiLanguage, now: number): string {
  const minutes = Math.max(1, Math.ceil((Date.parse(resetsAt) - now) / 60_000));
  const [day, hour, minute] = lang === "ko" ? ["일", "시간", "분"] : [" d", " h", " min"];
  const days = Math.floor(minutes / 1_440);
  const hours = Math.floor((minutes % 1_440) / 60);
  const parts =
    days > 0
      ? [`${days}${day}`, hours > 0 && `${hours}${hour}`]
      : [hours > 0 && `${hours}${hour}`, minutes % 60 > 0 && `${minutes % 60}${minute}`];
  return parts.filter(Boolean).join(" ");
}

export function currentLimit(window: RateLimitWindow, now: number) {
  return (
    !window.stale &&
    window.status !== "stale" &&
    window.status !== "expired" &&
    (window.resetsAt === null || Date.parse(window.resetsAt) > now)
  );
}

export function remainingLimit(window?: RateLimitWindow) {
  if (!window || window.stale || window.status === "stale" || window.status === "expired") {
    return null;
  }
  const used = window.usedPercent;
  if (used == null || !Number.isFinite(used)) return null;
  if ((window.status === "limited" || window.status === "restricted") && used < 100) {
    return null;
  }
  return Math.max(0, Math.min(100, 100 - Math.round(used)));
}
