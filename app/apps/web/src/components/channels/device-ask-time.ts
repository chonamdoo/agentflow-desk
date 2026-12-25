import type { UiLanguage } from "@codeden/contracts";

const LOCALE: Record<UiLanguage, string> = { en: "en-US", ko: "ko-KR" };

const pad = (n: number) => String(n).padStart(2, "0");

function withOffset(date: Date): string {
  const offset = -date.getTimezoneOffset();
  const size = Math.abs(offset);
  const day = [date.getFullYear(), pad(date.getMonth() + 1), pad(date.getDate())].join("-");
  const time = [date.getHours(), date.getMinutes(), date.getSeconds()].map(pad).join(":");
  return `${day}T${time}${offset < 0 ? "-" : "+"}${pad(Math.floor(size / 60))}:${pad(size % 60)}`;
}

export function deviceCalendarScope(now: Date) {
  const midnight = (days: number) =>
    new Date(now.getFullYear(), now.getMonth(), now.getDate() + days);
  return {
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    start: withOffset(midnight(0)),
    end: withOffset(midnight(2)),
  };
}

export function busyLabel(
  slot: { start: string; end: string },
  timeZone: string,
  lang: UiLanguage,
): string {
  return new Intl.DateTimeFormat(LOCALE[lang], {
    timeZone,
    month: "short",
    day: "numeric",
    weekday: "short",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).formatRange(new Date(slot.start), new Date(slot.end));
}
