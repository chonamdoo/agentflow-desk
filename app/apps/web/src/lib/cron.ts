import type { UiLanguage } from "@codeden/contracts";
import { Cron } from "croner";
import { useLocaleStore } from "@/stores/locale";

export const DAY_NAMES: Record<UiLanguage, string[]> = {
  en: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
  ko: ["일요일", "월요일", "화요일", "수요일", "목요일", "금요일", "토요일"],
};
const DAY_ALIASES: Record<string, number> = {
  sun: 0,
  mon: 1,
  tue: 2,
  wed: 3,
  thu: 4,
  fri: 5,
  sat: 6,
};

const isNum = (s: string) => /^\d+$/.test(s);
const pad = (s: string | number) => String(s).padStart(2, "0");

function ordinal(n: number): string {
  const rem = n % 100;
  if (rem >= 11 && rem <= 13) return `${n}th`;
  return `${n}${["th", "st", "nd", "rd"][n % 10] ?? "th"}`;
}

function dayNumber(token: string): number | null {
  const t = token.toLowerCase();
  if (isNum(t)) return Number(t) % 7;
  return DAY_ALIASES[t] ?? null;
}

/** "every Monday", "Mondays and Thursdays", "every weekday", "Monday to Wednesday", or null. */
function describeDays(field: string, lang: UiLanguage): string | null {
  const ko = lang === "ko";
  const names = DAY_NAMES[lang];
  if (field === "1-5" || field.toLowerCase() === "mon-fri") return ko ? "평일" : "every weekday";
  if (field === "0,6" || field === "6,0") return ko ? "주말" : "every weekend day";
  const range = field.split("-");
  if (range.length === 2) {
    const [a, b] = range.map((d) => dayNumber(d));
    if (a == null || b == null) return null;
    return ko ? `매주 ${names[a]}~${names[b]}` : `${names[a]} to ${names[b]}`;
  }
  const days = field.split(",").map(dayNumber);
  if (days.some((d) => d == null)) return null;
  if (ko) return `매주 ${days.map((d) => names[d ?? 0]).join(", ")}`;
  if (days.length === 1) return `every ${names[days[0] ?? 0]}`;
  const plural = days.map((d) => `${names[d ?? 0]}s`);
  return `${plural.slice(0, -1).join(", ")} and ${plural.at(-1)}`;
}

/**
 * A plain-English description of a 5-field cron expression ("Every Monday at 03:00",
 * "Every 15 minutes", "Weekdays at 09:30"). Unusual expressions fall back to "Custom schedule".
 */
export function describeCron(
  expression: string,
  lang: UiLanguage = useLocaleStore.getState().language,
): string {
  const ko = lang === "ko";
  const custom = ko ? "직접 정한 일정" : "Custom schedule";
  const parts = expression.trim().split(/\s+/);
  if (parts.length === 6) parts.shift(); // Seconds field.
  if (parts.length !== 5) return custom;
  const [min = "", hour = "", dom = "", month = "", dow = ""] = parts;
  const everyMin = /^\*\/(\d+)$/.exec(min);
  if (everyMin && hour === "*" && dom === "*" && month === "*" && dow === "*") {
    if (ko) return `${Number(everyMin[1])}분마다`;
    return everyMin[1] === "1" ? "Every minute" : `Every ${everyMin[1]} minutes`;
  }
  if (min === "*" && hour === "*" && dom === "*" && month === "*" && dow === "*")
    return ko ? "1분마다" : "Every minute";
  if (!isNum(min) || month !== "*") return custom;
  const everyHour = /^\*\/(\d+)$/.exec(hour);
  if (hour === "*" && dom === "*" && dow === "*") {
    return ko ? `매시 ${Number(min)}분` : `Every hour at :${pad(min)}`;
  }
  if (everyHour && dom === "*" && dow === "*") {
    return ko
      ? `${Number(everyHour[1])}시간마다 ${Number(min)}분`
      : `Every ${everyHour[1]} hours at :${pad(min)}`;
  }
  if (!isNum(hour)) return custom;
  const time = `${pad(hour)}:${pad(min)}`;
  if (dom === "*" && dow === "*") return ko ? `매일 ${time}` : `Every day at ${time}`;
  if (dom === "*") {
    const days = describeDays(dow, lang);
    if (!days) return custom;
    if (ko) return `${days} ${time}`;
    return `${days.charAt(0).toUpperCase()}${days.slice(1)} at ${time}`;
  }
  const doms = dom.split(",");
  if (dow === "*" && doms.every(isNum)) {
    if (ko) return `매월 ${doms.map((d) => `${Number(d)}일`).join(", ")} ${time}`;
    const days = doms.map((d) => ordinal(Number(d)));
    const list = days.length > 1 ? `${days.slice(0, -1).join(", ")} and ${days.at(-1)}` : days[0];
    return `Monthly on the ${list} at ${time}`;
  }
  return custom;
}

/** The parse error of a cron expression, or null when croner accepts it. */
export function cronError(expression: string, timezone?: string): string | null {
  try {
    new Cron(expression, timezone ? { timezone } : {});
    return null;
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

/** The next `count` occurrences after `after` (now), or [] for an invalid expression. */
export function nextRuns(
  expression: string,
  timezone: string | undefined,
  count: number,
  after?: Date,
): Date[] {
  try {
    return new Cron(expression, timezone ? { timezone } : {}).nextRuns(count, after);
  } catch {
    return [];
  }
}

export function timezoneOffsetMinutes(timezone: string, at: Date = new Date()): number {
  try {
    const name = new Intl.DateTimeFormat("en-US", {
      timeZone: timezone,
      timeZoneName: "longOffset",
    })
      .formatToParts(at)
      .find((part) => part.type === "timeZoneName")?.value;
    const match = /^GMT([+-])(\d{2}):(\d{2})/.exec(name ?? "");
    if (!match) return 0;
    const minutes = Number(match[2]) * 60 + Number(match[3]);
    return match[1] === "-" ? -minutes : minutes;
  } catch {
    return -at.getTimezoneOffset();
  }
}

const TIMEZONE_ALIASES: Readonly<Record<string, string>> = {
  "Asia/Calcutta": "Asia/Kolkata",
  "Asia/Saigon": "Asia/Ho_Chi_Minh",
  "Asia/Katmandu": "Asia/Kathmandu",
  "Europe/Kiev": "Europe/Kyiv",
};

export function canonicalizeTimezoneAlias(timezone: string): string {
  const trimmed = timezone.trim();
  return TIMEZONE_ALIASES[trimmed] ?? trimmed;
}

export function zoneObservesDst(timezone: string): boolean {
  const jan = timezoneOffsetMinutes(timezone, new Date(Date.UTC(2026, 0, 15, 12, 0, 0)));
  const jul = timezoneOffsetMinutes(timezone, new Date(Date.UTC(2026, 6, 15, 12, 0, 0)));
  return jan !== jul;
}

/** The machine's IANA timezone. */
export function localTimezone(): string {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
}

/** IANA timezones the browser knows (falls back to a short list). */
export function timezones(): string[] {
  const intl = Intl as { supportedValuesOf?: (key: string) => string[] };
  const list = intl.supportedValuesOf?.("timeZone") ?? ["UTC", "Europe/London", "America/New_York"];
  return list.includes("UTC") ? list : ["UTC", ...list];
}

/** "Mon, Nov 10, 03:00 AM" in the given language and timezone. */
export function formatAt(date: Date | string, lang: UiLanguage, timezone?: string): string {
  return new Date(date).toLocaleString(lang, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
    ...(timezone ? { timeZone: timezone } : {}),
  });
}
