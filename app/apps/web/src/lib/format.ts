import type { ItemOf, SessionStatus, SubagentStats, UiLanguage } from "@codeden/contracts";

type AgeUnit = "now" | "minute" | "hour" | "day";

function age(iso: string, now: number): { value: number; unit: AgeUnit } {
  const s = Math.max(0, Math.round((now - Date.parse(iso)) / 1000));
  if (s < 45) return { value: 0, unit: "now" };
  const m = Math.round(s / 60);
  if (m < 60) return { value: m, unit: "minute" };
  const h = Math.round(m / 60);
  if (h < 24) return { value: h, unit: "hour" };
  return { value: Math.round(h / 24), unit: "day" };
}

const SHORT_AGE: Record<UiLanguage, Record<AgeUnit, (n: number) => string>> = {
  en: { now: () => "now", minute: (n) => `${n}m`, hour: (n) => `${n}h`, day: (n) => `${n}d` },
  ko: {
    now: () => "방금",
    minute: (n) => `${n}분`,
    hour: (n) => `${n}시간`,
    day: (n) => `${n}일`,
  },
};

const AGE: Record<UiLanguage, Record<AgeUnit, (n: number) => string>> = {
  en: {
    now: () => "just now",
    minute: (n) => `${n} min ago`,
    hour: (n) => `${n} h ago`,
    day: (n) => (n === 1 ? "yesterday" : `${n} days ago`),
  },
  ko: {
    now: () => "방금 전",
    minute: (n) => `${n}분 전`,
    hour: (n) => `${n}시간 전`,
    day: (n) => (n === 1 ? "어제" : `${n}일 전`),
  },
};

/** "now", "3m", "2h", "4d" — compact age for dense lists. */
export function ageShort(iso: string, lang: UiLanguage, now = Date.now()): string {
  const { value, unit } = age(iso, now);
  return SHORT_AGE[lang][unit](value);
}

/** "just now", "3 min ago", "2 h ago", "yesterday". */
export function ago(iso: string, lang: UiLanguage, now = Date.now()): string {
  const { value, unit } = age(iso, now);
  return AGE[lang][unit](value);
}

const DATE_LOCALE: Record<UiLanguage, string> = { en: "en-US", ko: "ko-KR" };

function clock(date: Date, lang: UiLanguage): string {
  return date.toLocaleTimeString(DATE_LOCALE[lang], {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
}

/** "in 38 min", "in 2 h 30 min", "tomorrow 09:00", "Mon 09:00". */
export function until(iso: string, lang: UiLanguage, now = Date.now()): string {
  const target = new Date(iso);
  const mins = Math.round((target.getTime() - now) / 60_000);
  const ko = lang === "ko";
  if (mins <= 0) return ko ? "지금" : "now";
  if (mins < 60) return ko ? `${mins}분 뒤` : `in ${mins} min`;
  if (mins < 6 * 60) {
    const h = Math.floor(mins / 60);
    const m = mins % 60;
    if (ko) return m ? `${h}시간 ${m}분 뒤` : `${h}시간 뒤`;
    return m ? `in ${h} h ${m} min` : `in ${h} h`;
  }
  const time = clock(target, lang);
  const today = new Date(now);
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  if (target.toDateString() === today.toDateString()) return `${ko ? "오늘" : "today"} ${time}`;
  if (target.toDateString() === tomorrow.toDateString())
    return `${ko ? "내일" : "tomorrow"} ${time}`;
  // A weekday alone is ambiguous from a week out.
  if (mins >= 6 * 24 * 60)
    return `${target.toLocaleDateString(DATE_LOCALE[lang], { day: "numeric", month: "short" })} ${time}`;
  return `${target.toLocaleDateString(DATE_LOCALE[lang], { weekday: "short" })} ${time}`;
}

export function messageTimestamp(iso: string, lang: UiLanguage, now = Date.now()): string {
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const date = new Date(ms);
  const time = clock(date, lang);
  const today = new Date(now);
  if (date.toDateString() === today.toDateString()) return time;
  const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
  if (date.toDateString() === yesterday.toDateString())
    return `${lang === "ko" ? "어제" : "Yesterday"} ${time}`;
  const dateLabel =
    date.getFullYear() === today.getFullYear()
      ? date.toLocaleDateString(DATE_LOCALE[lang], { month: "short", day: "numeric" })
      : date.toLocaleDateString(DATE_LOCALE[lang], {
          year: "numeric",
          month: "short",
          day: "numeric",
        });
  return lang === "ko" ? `${dateLabel} ${time}` : `${dateLabel}, ${time}`;
}

/** "850ms", "4.2s", "1m 36s", "1h 4m". */
export function duration(ms: number, lang: UiLanguage): string {
  const [sec, min, hour] = lang === "ko" ? ["초", "분", "시간"] : ["s", "m", "h"];
  if (ms < 1000) return `${Math.round(ms)}ms`;
  const s = ms / 1000;
  if (s < 60) return `${s < 10 ? s.toFixed(1) : Math.round(s)}${sec}`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}${min} ${Math.round(s % 60)}${sec}`;
  return `${Math.floor(m / 60)}${hour} ${m % 60}${min}`;
}

export function compact(n: number): string {
  return new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 }).format(n);
}

export function usd(n: number): string {
  return new Intl.NumberFormat("en", {
    style: "currency",
    currency: "USD",
    maximumFractionDigits: n < 10 ? 2 : 0,
  }).format(n);
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

function countLabel(
  shown: string,
  count: number,
  noun: "token" | "tool call",
  lang: UiLanguage,
): string {
  if (lang === "ko") return noun === "token" ? `토큰 ${shown}` : `도구 ${shown}번`;
  return `${shown} ${count === 1 ? noun : `${noun}s`}`;
}

/**
 * A finished subagent's figures, only those its provider reported:
 * `["48.2k tokens", "23 tool calls", "1m 12s"]`; empty when there are none.
 */
export function subagentStatsParts(stats: SubagentStats | undefined, lang: UiLanguage): string[] {
  if (!stats) return [];
  const parts: string[] = [];
  const { totalTokens: tokens, toolUses, durationMs } = stats;
  if (tokens !== undefined)
    parts.push(countLabel(compact(tokens).replace("K", "k"), tokens, "token", lang));
  if (toolUses !== undefined) parts.push(countLabel(String(toolUses), toolUses, "tool call", lang));
  if (durationMs !== undefined) parts.push(duration(durationMs, lang));
  return parts;
}

/**
 * The same figures unrounded, for a tooltip:
 * `"48,213 tokens · 23 tool calls · 1m 12s (72,000 ms)"`; empty when there are none.
 */
export function subagentStatsTitle(stats: SubagentStats | undefined, lang: UiLanguage): string {
  if (!stats) return "";
  const exact = (n: number) => n.toLocaleString("en");
  const { totalTokens: tokens, toolUses, durationMs } = stats;
  const parts: string[] = [];
  if (tokens !== undefined) parts.push(countLabel(exact(tokens), tokens, "token", lang));
  if (toolUses !== undefined) parts.push(countLabel(exact(toolUses), toolUses, "tool call", lang));
  if (durationMs !== undefined)
    parts.push(`${duration(durationMs, lang)} (${exact(durationMs)} ms)`);
  return parts.join(" · ");
}

export function subagentState(
  item: ItemOf<"subagent">,
): ItemOf<"subagent">["status"] | "unconfirmed" {
  return item.unconfirmed && item.status === "cancelled" ? "unconfirmed" : item.status;
}

export type Tone = "running" | "waiting" | "done" | "failed" | "idle";

export const statusTone: Record<SessionStatus, Tone> = {
  created: "idle",
  queued: "idle",
  starting: "running",
  running: "running",
  waiting: "waiting",
  idle: "idle",
  interrupted: "waiting",
  completed: "done",
  failed: "failed",
  stopped: "idle",
};

/** Sessions that count as live work for Now / Next. */
export function isActive(status: SessionStatus): boolean {
  return (
    status === "running" || status === "waiting" || status === "starting" || status === "queued"
  );
}

/** `1.4 KB`, `2.1 MB`. */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}
