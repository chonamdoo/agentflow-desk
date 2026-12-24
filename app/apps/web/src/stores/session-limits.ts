import { type ProviderLimitReachedPayload, Timestamp } from "@codeden/contracts";
import { create } from "zustand";

const EARLIEST_RESUME_MS = -5_000;
const LATEST_RESUME_MS = 8 * 24 * 60 * 60 * 1000;

export interface SessionLimit {
  resetsAt: string | null;
  accountId: string | null;
  sessionAccountId: string | null | undefined;
  resumes: boolean;
  turnId: string | undefined;
}

interface SessionLimitsState {
  byId: Record<string, SessionLimit>;
  switchedTurn: Record<string, string>;
  record: (
    payload: ProviderLimitReachedPayload,
    at: { autoRetry: boolean; turnId: string | undefined; sessionAccountId?: string | null },
    now?: number,
  ) => void;
  markSwitched: (sessionId: string, turnId: string) => void;
  clear: () => void;
}

export const useSessionLimitsStore = create<SessionLimitsState>()((set) => ({
  byId: {},
  switchedTurn: {},
  record: (payload, { autoRetry, turnId, sessionAccountId }, now = Date.now()) => {
    const parsed = Timestamp.safeParse(payload.resetsAt);
    const resetsAt = parsed.success ? parsed.data : null;
    const wait = resetsAt ? Date.parse(resetsAt) - now : Number.NaN;
    const limit: SessionLimit = {
      resetsAt,
      accountId: payload.accountId ?? sessionAccountId ?? null,
      sessionAccountId,
      resumes: autoRetry && wait >= EARLIEST_RESUME_MS && wait <= LATEST_RESUME_MS,
      turnId,
    };
    set((s) => ({ byId: { ...s.byId, [payload.sessionId]: limit } }));
  },
  markSwitched: (sessionId, turnId) =>
    set((s) => ({ switchedTurn: { ...s.switchedTurn, [sessionId]: turnId } })),
  clear: () => set({ byId: {}, switchedTurn: {} }),
}));
