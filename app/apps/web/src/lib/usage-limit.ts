import type {
  LimitNotificationReason,
  LimitResumeReason,
  RateLimitWindow,
  UiLanguage,
} from "@codeden/contracts";
import type { MessageKey } from "@/lib/i18n";
import type { TranscriptState } from "@/lib/transcript/reducer";

export function windowRemainingPercent(window: RateLimitWindow): number | null {
  const used = window.usedPercent;
  if (used == null || !Number.isFinite(used)) return null;
  if ((window.status === "limited" || window.status === "restricted") && used < 100) {
    return null;
  }
  if (window.remainingIsZero === true || used >= 100) return 0;
  if (window.remainingIsZero === false && used > 99) return 0;
  return Math.max(1, Math.min(100, Math.round(100 - used)));
}

const LIMIT_RESUME_REASON_KEYS: Record<LimitResumeReason, MessageKey> = {
  setting_off: "limit.resume.reason.setting_off",
  reset_unknown: "limit.resume.reason.reset_unknown",
  attempts_exhausted: "limit.resume.reason.attempts_exhausted",
  stopped: "limit.resume.reason.stopped",
  expired: "limit.resume.reason.expired",
  account_changed: "limit.resume.reason.account_changed",
  policy_denied: "limit.resume.reason.policy_denied",
  notify_only: "limit.resume.reason.notify_only",
  cancelled: "limit.resume.reason.cancelled",
};

const LIMIT_NOTIFICATION_REASON_KEYS: Record<LimitNotificationReason, MessageKey> = {
  setting_off: "limit.notification.reason.setting_off",
  reset_unknown: "limit.notification.reason.reset_unknown",
  cancelled: "limit.notification.reason.cancelled",
  stopped: "limit.notification.reason.stopped",
  expired: "limit.notification.reason.expired",
  account_changed: "limit.notification.reason.account_changed",
  policy_denied: "limit.notification.reason.policy_denied",
  auto_resume_active: "limit.notification.reason.auto_resume_active",
};

export function limitResumeReasonKey(reason: string): MessageKey {
  return Object.hasOwn(LIMIT_RESUME_REASON_KEYS, reason)
    ? LIMIT_RESUME_REASON_KEYS[reason as LimitResumeReason]
    : "limit.resume.reason.unknown";
}

export function limitNotificationReasonKey(reason: string): MessageKey {
  return Object.hasOwn(LIMIT_NOTIFICATION_REASON_KEYS, reason)
    ? LIMIT_NOTIFICATION_REASON_KEYS[reason as LimitNotificationReason]
    : "limit.notification.reason.unknown";
}

export type LimitOutlook = "unknown" | "passed" | "resumes" | "manual" | "unsure";

export function limitOutlook({
  resetsAt,
  scheduled,
  autoRetry,
  now = Date.now(),
}: {
  resetsAt: string | null;
  scheduled: boolean | null;
  autoRetry: boolean;
  now?: number;
}): LimitOutlook {
  const at = resetsAt ? Date.parse(resetsAt) : Number.NaN;
  if (Number.isNaN(at)) return "unknown";
  if (at <= now) return "passed";
  if (!autoRetry || scheduled === false) return "manual";
  return scheduled ? "resumes" : "unsure";
}

function rootTurnIds(state: TranscriptState | undefined): readonly string[] {
  return state?.rootThreadId ? (state.threads[state.rootThreadId]?.turnIds ?? []) : [];
}

export function lastTurnId(state: TranscriptState | undefined): string | undefined {
  return rootTurnIds(state).at(-1);
}

export function mayCallBot(
  state: TranscriptState | undefined,
  turnId: string | null | undefined,
): boolean {
  if (!state || !turnId) return false;
  return Object.values(state.items).some(
    ({ item, turnId: owner }) =>
      owner === turnId && item.kind === "user_message" && item.input.text.includes("@"),
  );
}

export function limitStreak(state: TranscriptState | undefined): number {
  const ids = rootTurnIds(state);
  let streak = 0;
  for (const id of ids.toReversed()) {
    const turn = state?.turns[id];
    if (turn?.status !== "failed" || turn.error?.code !== "usage_limit_reached") break;
    streak += 1;
  }
  return streak;
}

interface ZonedParts {
  readonly y: number;
  readonly m: number;
  readonly d: number;
  readonly hh: string;
  readonly mm: string;
  readonly abbr: string;
  readonly offset: string;
  readonly tzLabel: string;
}

function resolveZonedParts(date: Date, timeZone?: string): ZonedParts | null {
  try {
    const tzOption = timeZone ? { timeZone } : {};
    const fmt = new Intl.DateTimeFormat("en-US", {
      ...tzOption,
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
      timeZoneName: "shortOffset",
    });
    const map: Record<string, string> = {};
    for (const part of fmt.formatToParts(date)) {
      map[part.type] = part.value;
    }
    const shortFmt = new Intl.DateTimeFormat("en-US", {
      ...tzOption,
      timeZoneName: "short",
    });
    let abbr = "";
    for (const part of shortFmt.formatToParts(date)) {
      if (part.type === "timeZoneName") abbr = part.value;
    }
    const resolvedTz = timeZone ?? fmt.resolvedOptions().timeZone;
    const rawOffset = (map.timeZoneName ?? "GMT").replace("GMT", "UTC");
    const offset = rawOffset === "UTC" ? "UTC+0" : rawOffset;
    if (resolvedTz === "Asia/Seoul") abbr = "KST";
    if (resolvedTz === "UTC" || resolvedTz === "Etc/UTC") abbr = "UTC";
    const normalizedAbbr =
      abbr && !abbr.startsWith("GMT") && abbr !== offset && abbr !== "UTC" ? abbr : "";
    const tzLabel = normalizedAbbr ? `${normalizedAbbr} (${offset})` : offset;
    return {
      y: Number(map.year),
      m: Number(map.month),
      d: Number(map.day),
      hh: map.hour ?? "00",
      mm: map.minute ?? "00",
      abbr: normalizedAbbr || offset,
      offset,
      tzLabel,
    };
  } catch {
    return null;
  }
}

function calendarDayOrdinal(y: number, m: number, d: number): number {
  return Math.floor(Date.UTC(y, m - 1, d) / 86_400_000);
}

export function formatQuotaInstant(
  iso: string,
  lang: UiLanguage,
  now = new Date(),
  options?: { readonly timeZone?: string; readonly alwaysDate?: boolean },
): string {
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const t = resolveZonedParts(new Date(ms), options?.timeZone);
  const n = resolveZonedParts(now, options?.timeZone);
  if (!t || !n) return "";
  const diffDays = calendarDayOrdinal(t.y, t.m, t.d) - calendarDayOrdinal(n.y, n.m, n.d);
  const alwaysDate = options?.alwaysDate ?? true;
  let dayPrefix: string;
  if (diffDays === 0) {
    dayPrefix =
      lang === "ko"
        ? alwaysDate
          ? `오늘 ${t.m}/${t.d}`
          : "오늘"
        : alwaysDate
          ? `today ${t.m}/${t.d}`
          : "today";
  } else if (diffDays === 1) {
    const datePart = t.y !== n.y ? `${t.y}.${t.m}/${t.d}` : `${t.m}/${t.d}`;
    dayPrefix = lang === "ko" ? `내일 ${datePart}` : `tomorrow ${datePart}`;
  } else if (diffDays === -1) {
    const datePart = t.y !== n.y ? `${t.y}.${t.m}/${t.d}` : `${t.m}/${t.d}`;
    dayPrefix = lang === "ko" ? `어제 ${datePart}` : `yesterday ${datePart}`;
  } else if (t.y !== n.y) {
    dayPrefix = `${t.y}.${t.m}/${t.d}`;
  } else {
    dayPrefix = `${t.m}/${t.d}`;
  }
  return lang === "ko"
    ? `${dayPrefix} ${t.hh}:${t.mm} ${t.tzLabel}`
    : `${dayPrefix} at ${t.hh}:${t.mm} ${t.tzLabel}`;
}

export function formatMeasuredClock(
  iso: string | null | undefined,
  lang: UiLanguage = "ko",
  nowMs?: number,
  timeZone?: string,
): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const t = resolveZonedParts(new Date(ms), timeZone);
  if (!t) return "";
  const n = resolveZonedParts(new Date(nowMs ?? Date.now()), timeZone);
  const diffDays = n ? calendarDayOrdinal(t.y, t.m, t.d) - calendarDayOrdinal(n.y, n.m, n.d) : 0;
  const tzShort = t.abbr;
  if (diffDays === 0) {
    return lang === "ko"
      ? `${t.hh}:${t.mm} ${tzShort}에 잼`
      : `measured ${t.hh}:${t.mm} ${tzShort}`;
  }
  const datePart = n && t.y !== n.y ? `${t.y}.${t.m}/${t.d}` : `${t.m}/${t.d}`;
  if (diffDays === -1) {
    return lang === "ko"
      ? `어제 ${datePart} ${t.hh}:${t.mm} ${tzShort}에 잼`
      : `measured yesterday ${datePart} ${t.hh}:${t.mm} ${tzShort}`;
  }
  return lang === "ko"
    ? `${datePart} ${t.hh}:${t.mm} ${tzShort}에 잼`
    : `measured ${datePart} ${t.hh}:${t.mm} ${tzShort}`;
}

export function limitResetLabel(
  resetsAt: string,
  lang: UiLanguage,
  now = new Date(),
  timeZone?: string,
): string {
  return formatQuotaInstant(resetsAt, lang, now, { timeZone, alwaysDate: true });
}
