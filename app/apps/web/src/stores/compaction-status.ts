import { create } from "zustand";
import type { TranscriptState } from "@/lib/transcript/reducer";

export type CompactionPhase = "idle" | "busy" | "done" | "failed" | "interrupted";

export interface CompactionStatusEntry {
  readonly phase: CompactionPhase;
  readonly requestSeq: number;
  readonly error: string | null;
  readonly focus: string | null;
  readonly anchorTurnId: string | null;
}

export interface CompactionStatusState {
  bySession: Record<string, CompactionStatusEntry>;
  nextSeq: number;
  begin: (sessionId: string, focus?: string | null, anchorTurnId?: string | null) => number;
  succeed: (sessionId: string, requestSeq: number, anchorTurnId?: string | null) => void;
  fail: (sessionId: string, requestSeq: number, error: string) => void;
  recordRefusal: (sessionId: string, error: string) => void;
  interrupt: (sessionId: string, requestSeq?: number) => void;
  dismiss: (sessionId: string) => void;
  resetAll: () => void;
}

const IDLE_ENTRY: CompactionStatusEntry = {
  phase: "idle",
  requestSeq: 0,
  error: null,
  focus: null,
  anchorTurnId: null,
};

export const useCompactionStatusStore = create<CompactionStatusState>()((set, get) => ({
  bySession: {},
  nextSeq: 1,
  begin: (sessionId, focus = null, anchorTurnId = null) => {
    const seq = get().nextSeq;
    set((state) => ({
      nextSeq: seq + 1,
      bySession: {
        ...state.bySession,
        [sessionId]: {
          phase: "busy",
          requestSeq: seq,
          error: null,
          focus: focus ?? null,
          anchorTurnId: anchorTurnId ?? null,
        },
      },
    }));
    return seq;
  },
  succeed: (sessionId, requestSeq, anchorTurnId = null) => {
    set((state) => {
      const current = state.bySession[sessionId];
      if (!current || current.requestSeq !== requestSeq) return state;
      return {
        bySession: {
          ...state.bySession,
          [sessionId]: {
            ...current,
            phase: "done",
            error: null,
            anchorTurnId: current.anchorTurnId ?? anchorTurnId ?? null,
          },
        },
      };
    });
  },
  fail: (sessionId, requestSeq, error) => {
    set((state) => {
      const current = state.bySession[sessionId];
      if (!current || current.requestSeq !== requestSeq) return state;
      return {
        bySession: {
          ...state.bySession,
          [sessionId]: {
            ...current,
            phase: "failed",
            error: error || null,
          },
        },
      };
    });
  },
  recordRefusal: (sessionId, error) => {
    const seq = get().nextSeq;
    set((state) => ({
      nextSeq: seq + 1,
      bySession: {
        ...state.bySession,
        [sessionId]: {
          phase: "failed",
          requestSeq: seq,
          error: error || null,
          focus: state.bySession[sessionId]?.focus ?? null,
          anchorTurnId: null,
        },
      },
    }));
  },
  interrupt: (sessionId, requestSeq) => {
    set((state) => {
      const current = state.bySession[sessionId];
      if (!current || current.phase === "idle") return state;
      if (requestSeq !== undefined && current.requestSeq !== requestSeq) return state;
      return {
        bySession: {
          ...state.bySession,
          [sessionId]: {
            ...current,
            phase: "interrupted",
          },
        },
      };
    });
  },
  dismiss: (sessionId) => {
    set((state) => {
      if (!(sessionId in state.bySession)) return state;
      const next = { ...state.bySession };
      delete next[sessionId];
      return { bySession: next };
    });
  },
  resetAll: () => set({ bySession: {} }),
}));

export function latestTurnIdOf(
  transcript: TranscriptState | undefined,
  threadId: string | null | undefined,
): string | null {
  if (!transcript || !threadId) return null;
  const turnIds = transcript.threads[threadId]?.turnIds;
  return turnIds && turnIds.length > 0 ? (turnIds[turnIds.length - 1] ?? null) : null;
}

export function resolveEffectiveCompactionStatus(
  entry: CompactionStatusEntry | undefined,
  transcript: TranscriptState | undefined,
  threadId: string | null | undefined,
  offline = false,
): CompactionStatusEntry {
  if (entry && entry.phase === "busy") {
    return offline ? { ...entry, phase: "interrupted" } : entry;
  }

  let activeEntry = entry;
  if (entry && entry.phase === "done") {
    const latestTurnId = latestTurnIdOf(transcript, threadId);
    if (latestTurnId && entry.anchorTurnId !== null && latestTurnId !== entry.anchorTurnId) {
      activeEntry = undefined;
    }
  }

  if (transcript && threadId) {
    const turnIds = transcript.threads[threadId]?.turnIds ?? [];
    for (let i = turnIds.length - 1; i >= 0; i--) {
      const turn = transcript.turns[turnIds[i] ?? ""];
      if (!turn || turn.kind !== "compact") continue;
      const isLastTurn = i === turnIds.length - 1;
      if (turn.status === "running") {
        return {
          phase: offline ? "interrupted" : "busy",
          requestSeq: activeEntry?.requestSeq ?? 0,
          error: null,
          focus: activeEntry?.focus ?? null,
          anchorTurnId: activeEntry?.anchorTurnId ?? null,
        };
      }
      if (!isLastTurn) break;
      if (activeEntry && (activeEntry.phase === "failed" || activeEntry.phase === "interrupted")) {
        return activeEntry;
      }
      if (turn.status === "failed") {
        return {
          phase: "failed",
          requestSeq: activeEntry?.requestSeq ?? 0,
          error: turn.error?.message ?? activeEntry?.error ?? null,
          focus: activeEntry?.focus ?? null,
          anchorTurnId: activeEntry?.anchorTurnId ?? null,
        };
      }
      if (turn.status === "interrupted") {
        return {
          phase: "interrupted",
          requestSeq: activeEntry?.requestSeq ?? 0,
          error: turn.error?.message ?? activeEntry?.error ?? null,
          focus: activeEntry?.focus ?? null,
          anchorTurnId: activeEntry?.anchorTurnId ?? null,
        };
      }
      if (turn.status === "completed") {
        return {
          phase: "done",
          requestSeq: activeEntry?.requestSeq ?? 0,
          error: null,
          focus: activeEntry?.focus ?? null,
          anchorTurnId: turn.id,
        };
      }
      break;
    }
  }

  return activeEntry ?? IDLE_ENTRY;
}

export function isCompactionRetryAllowed({
  phase,
  offline,
  viewOnly,
  blockedReason,
  supported,
}: {
  phase: CompactionPhase;
  offline: boolean;
  viewOnly: boolean;
  blockedReason: string | null;
  supported: boolean;
}): boolean {
  if (phase !== "failed" && phase !== "interrupted") return false;
  if (!supported || offline || viewOnly || blockedReason !== null) return false;
  return true;
}
