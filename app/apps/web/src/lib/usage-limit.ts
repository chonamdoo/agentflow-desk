import type { LimitResumeReason, UiLanguage } from "@codeden/contracts";
import type { MessageKey } from "@/lib/i18n";
import type { TranscriptState } from "@/lib/transcript/reducer";

const LIMIT_RESUME_REASON_KEYS: Record<LimitResumeReason, MessageKey> = {
  setting_off: "limit.resume.reason.setting_off",
  reset_unknown: "limit.resume.reason.reset_unknown",
  attempts_exhausted: "limit.resume.reason.attempts_exhausted",
  stopped: "limit.resume.reason.stopped",
  expired: "limit.resume.reason.expired",
  account_changed: "limit.resume.reason.account_changed",
  policy_denied: "limit.resume.reason.policy_denied",
};

export function limitResumeReasonKey(reason: string): MessageKey {
  return Object.hasOwn(LIMIT_RESUME_REASON_KEYS, reason)
    ? LIMIT_RESUME_REASON_KEYS[reason as LimitResumeReason]
    : "limit.resume.reason.unknown";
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

export function limitResetLabel(resetsAt: string, lang: UiLanguage, now = new Date()): string {
  const at = new Date(resetsAt);
  const locale = lang === "ko" ? "ko-KR" : "en-US";
  const time = at.toLocaleTimeString(locale, {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
  const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  const day =
    at.toDateString() === now.toDateString()
      ? lang === "ko"
        ? "오늘"
        : "today"
      : at.toDateString() === tomorrow.toDateString()
        ? lang === "ko"
          ? "내일"
          : "tomorrow"
        : at.toLocaleDateString(locale, { month: "long", day: "numeric" });
  return lang === "ko" ? `${day} ${time}` : `${day} at ${time}`;
}
