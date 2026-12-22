import { create } from "zustand";
import { persist } from "zustand/middleware";

const MAX_SEEN_SESSIONS = 200;

interface WorkSeenState {
  seen: Record<string, number>;
  markSeen: (sessionId: string, answerCount: number) => void;
}

export const useWorkSeenStore = create<WorkSeenState>()(
  persist(
    (set) => ({
      seen: {},
      markSeen: (sessionId, answerCount) =>
        set((s) => {
          if (s.seen[sessionId] === answerCount) return s;
          const { [sessionId]: _previous, ...rest } = s.seen;
          const kept = Object.entries(rest).slice(-(MAX_SEEN_SESSIONS - 1));
          return { seen: { ...Object.fromEntries(kept), [sessionId]: answerCount } };
        }),
    }),
    { name: "agentflow.work-seen", version: 1 },
  ),
);

export function unreadAnswers(seen: number | undefined, answerCount: number): number {
  return seen === undefined ? 0 : Math.max(0, answerCount - seen);
}
