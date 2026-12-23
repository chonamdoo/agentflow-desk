import type { UiLanguage } from "@codeden/contracts";
import type { TranscriptState } from "@/lib/transcript/reducer";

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
      owner === turnId &&
      item.kind === "user_message" &&
      item.input.origin !== "completion_check" &&
      item.input.text.includes("@"),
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
