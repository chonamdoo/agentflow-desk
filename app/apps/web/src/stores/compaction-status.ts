import { create } from "zustand";
import type { TranscriptState } from "@/lib/transcript/reducer";

export type CompactionPhase = "idle" | "busy" | "done" | "failed" | "interrupted";

export interface CompactionStatusEntry {
  readonly phase: CompactionPhase;
  readonly requestSeq: number;
  readonly error: string | null;
  readonly focus: string | null;
}

export interface CompactionStatusState {
  bySession: Record<string, CompactionStatusEntry>;
  nextSeq: number;
  begin: (sessionId: string, focus?: string | null) => number;
  succeed: (sessionId: string, requestSeq: number) => void;
  fail: (sessionId: string, requestSeq: number, error: string) => void;
  interrupt: (sessionId: string, requestSeq?: number) => void;
  dismiss: (sessionId: string) => void;
  resetAll: () => void;
}

const IDLE_ENTRY: CompactionStatusEntry = {
  phase: "idle",
  requestSeq: 0,
  error: null,
  focus: null,
};

export const useCompactionStatusStore = create<CompactionStatusState>()((set, get) => ({
  bySession: {},
  nextSeq: 1,
  begin: (sessionId, focus = null) => {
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
        },
      },
    }));
    return seq;
  },
  succeed: (sessionId, requestSeq) => {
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

export function resolveEffectiveCompactionStatus(
  entry: CompactionStatusEntry | undefined,
  transcript: TranscriptState | undefined,
  threadId: string | null | undefined,
): CompactionStatusEntry {
  if (entry && entry.phase === "busy") return entry;

  if (transcript && threadId) {
    const turnIds = transcript.threads[threadId]?.turnIds ?? [];
    for (let i = turnIds.length - 1; i >= 0; i--) {
      const turn = transcript.turns[turnIds[i] ?? ""];
      if (!turn || turn.kind !== "compact") continue;
      const isLastTurn = i === turnIds.length - 1;
      if (turn.status === "running") {
        return {
          phase: "busy",
          requestSeq: entry?.requestSeq ?? 0,
          error: null,
          focus: entry?.focus ?? null,
        };
      }
      if (!isLastTurn) break;
      if (entry && (entry.phase === "failed" || entry.phase === "interrupted")) {
        return entry;
      }
      if (turn.status === "failed") {
        return {
          phase: "failed",
          requestSeq: entry?.requestSeq ?? 0,
          error: turn.error?.message ?? entry?.error ?? null,
          focus: entry?.focus ?? null,
        };
      }
      if (turn.status === "interrupted") {
        return {
          phase: "interrupted",
          requestSeq: entry?.requestSeq ?? 0,
          error: turn.error?.message ?? entry?.error ?? null,
          focus: entry?.focus ?? null,
        };
      }
      if (turn.status === "completed") {
        return {
          phase: "done",
          requestSeq: entry?.requestSeq ?? 0,
          error: null,
          focus: entry?.focus ?? null,
        };
      }
      break;
    }
  }

  return entry ?? IDLE_ENTRY;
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
