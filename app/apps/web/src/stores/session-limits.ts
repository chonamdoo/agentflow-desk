import { type ProviderLimitReachedPayload, Timestamp } from "@codeden/contracts";
import { create } from "zustand";

const EARLIEST_RESUME_MS = -5_000;
const LATEST_RESUME_MS = 8 * 24 * 60 * 60 * 1000;

export interface SessionLimit {
  resetsAt: string | null;
  accountId: string | null;
  resumes: boolean;
}

interface SessionLimitsState {
  byId: Record<string, SessionLimit>;
  record: (payload: ProviderLimitReachedPayload, autoRetry: boolean, now?: number) => void;
  clear: () => void;
}

export const useSessionLimitsStore = create<SessionLimitsState>()((set) => ({
  byId: {},
  record: (payload, autoRetry, now = Date.now()) => {
    const parsed = Timestamp.safeParse(payload.resetsAt);
    const resetsAt = parsed.success ? parsed.data : null;
    const wait = resetsAt ? Date.parse(resetsAt) - now : Number.NaN;
    const limit: SessionLimit = {
      resetsAt,
      accountId: payload.accountId ?? null,
      resumes: autoRetry && wait >= EARLIEST_RESUME_MS && wait <= LATEST_RESUME_MS,
    };
    set((s) => ({ byId: { ...s.byId, [payload.sessionId]: limit } }));
  },
  clear: () => set({ byId: {} }),
}));
