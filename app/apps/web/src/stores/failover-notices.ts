import type { HandoffSessionRequest } from "@codeden/contracts";
import { create } from "zustand";

export interface FailedHandoffNotice {
  readonly req: HandoffSessionRequest;
  readonly errorMessage: string;
}

interface FailoverNoticesState {
  readonly epoch: number;
  readonly failedHandoffs: Record<string, FailedHandoffNotice>;
  readonly setFailedHandoff: (
    sessionId: string,
    req: HandoffSessionRequest,
    errorMessage: string,
  ) => void;
  readonly clearFailedHandoff: (sessionId: string) => void;
  readonly clear: () => void;
}

export const useFailoverNoticesStore = create<FailoverNoticesState>()((set) => ({
  epoch: 0,
  failedHandoffs: {},
  setFailedHandoff: (sessionId, req, errorMessage) =>
    set((s) => ({
      failedHandoffs: {
        ...s.failedHandoffs,
        [sessionId]: { req, errorMessage },
      },
    })),
  clearFailedHandoff: (sessionId) =>
    set((s) => {
      if (!(sessionId in s.failedHandoffs)) return s;
      const next = { ...s.failedHandoffs };
      delete next[sessionId];
      return { failedHandoffs: next };
    }),
  clear: () => set((s) => ({ epoch: s.epoch + 1, failedHandoffs: {} })),
}));
