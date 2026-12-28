import type { Session } from "@codeden/contracts";
import { create } from "zustand";

const STORAGE_KEY = "nara-session-read-v1";

export interface PersistedReadState {
  baselineMs: number | null;
  seenUpdatedAt: Record<string, string>;
}

function loadState(): PersistedReadState {
  if (typeof window === "undefined") {
    return { baselineMs: null, seenUpdatedAt: {} };
  }
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { baselineMs: null, seenUpdatedAt: {} };
    const parsed = JSON.parse(raw) as Partial<PersistedReadState>;
    const baselineMs =
      typeof parsed.baselineMs === "number" && Number.isFinite(parsed.baselineMs)
        ? parsed.baselineMs
        : null;
    const seenUpdatedAt: Record<string, string> = {};
    if (parsed.seenUpdatedAt && typeof parsed.seenUpdatedAt === "object") {
      for (const [k, v] of Object.entries(parsed.seenUpdatedAt)) {
        if (typeof v === "string") seenUpdatedAt[k] = v;
      }
    }
    return { baselineMs, seenUpdatedAt };
  } catch {
    return { baselineMs: null, seenUpdatedAt: {} };
  }
}

function saveState(state: PersistedReadState) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    return;
  }
}

function parseMs(iso: string | undefined): number {
  if (!iso) return 0;
  const ms = Date.parse(iso);
  return Number.isFinite(ms) ? ms : 0;
}

interface SessionReadStore extends PersistedReadState {
  syncSnapshot: (sessions: readonly Session[], activeSessionId?: string) => void;
  markSeen: (sessionId: string, updatedAt: string) => void;
  resetForTests: () => void;
}

const initial = loadState();

export const useSessionReadStore = create<SessionReadStore>((set, get) => ({
  baselineMs: initial.baselineMs,
  seenUpdatedAt: initial.seenUpdatedAt,
  syncSnapshot: (sessions, activeSessionId) => {
    const prev = get();
    let changed = false;
    let baselineMs = prev.baselineMs;
    const seenUpdatedAt = { ...prev.seenUpdatedAt };

    if (baselineMs === null && sessions.length > 0) {
      baselineMs = sessions.reduce((max, s) => Math.max(max, parseMs(s.updatedAt)), 0);
      for (const s of sessions) {
        seenUpdatedAt[s.id] = s.updatedAt;
      }
      changed = true;
    }

    if (activeSessionId) {
      const active = sessions.find((s) => s.id === activeSessionId);
      if (active && seenUpdatedAt[active.id] !== active.updatedAt) {
        seenUpdatedAt[active.id] = active.updatedAt;
        changed = true;
      }
    }

    if (!changed) return;
    saveState({ baselineMs, seenUpdatedAt });
    set({ baselineMs, seenUpdatedAt });
  },
  markSeen: (sessionId, updatedAt) => {
    const prev = get();
    if (prev.seenUpdatedAt[sessionId] === updatedAt) return;
    const seenUpdatedAt = { ...prev.seenUpdatedAt, [sessionId]: updatedAt };
    const baselineMs = prev.baselineMs ?? parseMs(updatedAt);
    saveState({ baselineMs, seenUpdatedAt });
    set({ baselineMs, seenUpdatedAt });
  },
  resetForTests: () => {
    const next = { baselineMs: null, seenUpdatedAt: {} };
    saveState(next);
    set(next);
  },
}));

export function isSessionUnread(
  session: Pick<Session, "id" | "updatedAt">,
  activeSessionId: string | undefined,
  state: PersistedReadState,
): boolean {
  if (activeSessionId && session.id === activeSessionId) return false;
  const updatedMs = parseMs(session.updatedAt);
  if (updatedMs <= 0) return false;
  const seen = state.seenUpdatedAt[session.id];
  if (seen) return updatedMs > parseMs(seen);
  if (state.baselineMs === null) return false;
  return updatedMs > state.baselineMs;
}
