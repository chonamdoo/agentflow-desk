import type { Session } from "@codeden/contracts";
import { create } from "zustand";

const STORAGE_KEY = "nara-session-read-v2";
const LEGACY_STORAGE_KEY = "nara-session-read-v1";
const DEFAULT_HOST_BUCKET = "__default__";

export interface PersistedReadState {
  baselineMs: number | null;
  seenUpdatedAt: Record<string, string>;
}

interface ScopedPersistedReadState {
  v: 2;
  activeHostId: string | null;
  legacyMigrated?: boolean;
  byHost: Record<string, PersistedReadState>;
}

export interface SessionReadScopeInput {
  readonly draftScope: {
    readonly origin: string;
    readonly hostEnvironmentId: string;
    readonly accountScope: string | null;
  } | null;
  readonly accountScope: string | null;
  readonly identitySettled?: boolean;
}

export function resolveSessionReadScope(state: SessionReadScopeInput): string | null {
  if (state.draftScope) {
    const account = state.accountScope ?? state.draftScope.accountScope ?? "";
    const base = `${state.draftScope.origin}::${state.draftScope.hostEnvironmentId}`;
    return account ? `${base}::${account}` : base;
  }
  if (!state.identitySettled) return null;
  const origin = typeof window !== "undefined" ? window.location?.origin : "";
  if (!origin) return null;
  return state.accountScope ? `${origin}::${state.accountScope}` : origin;
}

function emptyReadState(): PersistedReadState {
  return { baselineMs: null, seenUpdatedAt: {} };
}

function bucketKey(hostInstanceId: string | null | undefined): string {
  return hostInstanceId && hostInstanceId.length > 0 ? hostInstanceId : DEFAULT_HOST_BUCKET;
}

function sanitizeBucket(raw: unknown): PersistedReadState {
  if (!raw || typeof raw !== "object") return emptyReadState();
  const parsed = raw as Partial<PersistedReadState>;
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
}

function hasReadEntries(state: PersistedReadState): boolean {
  return state.baselineMs !== null || Object.keys(state.seenUpdatedAt).length > 0;
}

function loadLegacyV1(): PersistedReadState | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage.getItem(LEGACY_STORAGE_KEY);
    if (!raw) return null;
    const sanitized = sanitizeBucket(JSON.parse(raw));
    return hasReadEntries(sanitized) ? sanitized : null;
  } catch {
    return null;
  }
}

function removeLegacyV1() {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.removeItem(LEGACY_STORAGE_KEY);
  } catch {
    return;
  }
}

function loadState(): ScopedPersistedReadState {
  if (typeof window === "undefined") {
    return { v: 2, activeHostId: null, legacyMigrated: false, byHost: {} };
  }
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      const legacy = loadLegacyV1();
      if (legacy) {
        return {
          v: 2,
          activeHostId: null,
          legacyMigrated: false,
          byHost: { [DEFAULT_HOST_BUCKET]: legacy },
        };
      }
      return { v: 2, activeHostId: null, legacyMigrated: true, byHost: {} };
    }
    const parsed = JSON.parse(raw) as Partial<ScopedPersistedReadState>;
    if (parsed.v !== 2 || !parsed.byHost || typeof parsed.byHost !== "object") {
      return { v: 2, activeHostId: null, legacyMigrated: true, byHost: {} };
    }
    const byHost: Record<string, PersistedReadState> = {};
    for (const [hostId, bucket] of Object.entries(parsed.byHost)) {
      if (hostId.length > 0) {
        byHost[hostId] = sanitizeBucket(bucket);
      }
    }
    const activeHostId =
      typeof parsed.activeHostId === "string" && parsed.activeHostId.length > 0
        ? parsed.activeHostId
        : null;
    return {
      v: 2,
      activeHostId,
      legacyMigrated: parsed.legacyMigrated ?? true,
      byHost,
    };
  } catch {
    return { v: 2, activeHostId: null, legacyMigrated: true, byHost: {} };
  }
}

function saveState(state: ScopedPersistedReadState) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    return;
  }
}

function removePersistedState() {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.removeItem(STORAGE_KEY);
    window.localStorage.removeItem(LEGACY_STORAGE_KEY);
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
  hostInstanceId: string | null;
  legacyMigrated: boolean;
  byHost: Record<string, PersistedReadState>;
  setHostScope: (hostInstanceId: string | null) => void;
  clearForAuthLoss: () => void;
  syncSnapshot: (
    sessions: readonly Session[],
    activeSessionId?: string,
    hostInstanceId?: string | null,
  ) => void;
  markSeen: (sessionId: string, updatedAt: string) => void;
  resetForTests: () => void;
}

const initial = loadState();
const initialSlice = initial.byHost[bucketKey(initial.activeHostId)] ?? emptyReadState();

export const useSessionReadStore = create<SessionReadStore>((set, get) => ({
  baselineMs: initialSlice.baselineMs,
  seenUpdatedAt: initialSlice.seenUpdatedAt,
  hostInstanceId: initial.activeHostId,
  legacyMigrated: initial.legacyMigrated ?? true,
  byHost: initial.byHost,
  setHostScope: (hostInstanceId) => {
    const prev = get();
    const normalized = hostInstanceId && hostInstanceId.length > 0 ? hostInstanceId : null;
    if (prev.hostInstanceId === normalized) return;
    const byHost: Record<string, PersistedReadState> = { ...prev.byHost };
    if (prev.hostInstanceId !== null) {
      const prevSlice: PersistedReadState = {
        baselineMs: prev.baselineMs,
        seenUpdatedAt: prev.seenUpdatedAt,
      };
      if (hasReadEntries(prevSlice)) {
        byHost[bucketKey(prev.hostInstanceId)] = prevSlice;
      } else {
        delete byHost[bucketKey(prev.hostInstanceId)];
      }
    } else if (hasReadEntries({ baselineMs: prev.baselineMs, seenUpdatedAt: prev.seenUpdatedAt })) {
      byHost[DEFAULT_HOST_BUCKET] = {
        baselineMs: prev.baselineMs,
        seenUpdatedAt: prev.seenUpdatedAt,
      };
    }
    let legacyMigrated = prev.legacyMigrated;
    if (
      !legacyMigrated &&
      normalized !== null &&
      !Object.hasOwn(byHost, normalized) &&
      Object.hasOwn(byHost, DEFAULT_HOST_BUCKET)
    ) {
      const legacySlice = byHost[DEFAULT_HOST_BUCKET];
      if (legacySlice && hasReadEntries(legacySlice)) {
        byHost[normalized] = legacySlice;
      }
      delete byHost[DEFAULT_HOST_BUCKET];
      legacyMigrated = true;
      removeLegacyV1();
    }
    const nextSlice = byHost[bucketKey(normalized)] ?? emptyReadState();
    saveState({ v: 2, activeHostId: normalized, legacyMigrated, byHost });
    set({
      hostInstanceId: normalized,
      legacyMigrated,
      byHost,
      baselineMs: nextSlice.baselineMs,
      seenUpdatedAt: nextSlice.seenUpdatedAt,
    });
  },
  clearForAuthLoss: () => {
    const prev = get();
    const targetKey = bucketKey(prev.hostInstanceId);
    const byHost: Record<string, PersistedReadState> = { ...prev.byHost };
    delete byHost[targetKey];
    if (Object.keys(byHost).length === 0) {
      removePersistedState();
    } else {
      saveState({
        v: 2,
        activeHostId: prev.hostInstanceId,
        legacyMigrated: prev.legacyMigrated,
        byHost,
      });
    }
    set({
      byHost,
      baselineMs: null,
      seenUpdatedAt: {},
    });
  },
  syncSnapshot: (sessions, activeSessionId, hostInstanceId) => {
    if (hostInstanceId !== undefined) {
      get().setHostScope(hostInstanceId);
    }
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
    const nextSlice: PersistedReadState = { baselineMs, seenUpdatedAt };
    const byHost = { ...prev.byHost, [bucketKey(prev.hostInstanceId)]: nextSlice };
    saveState({
      v: 2,
      activeHostId: prev.hostInstanceId,
      legacyMigrated: prev.legacyMigrated,
      byHost,
    });
    set({ baselineMs, seenUpdatedAt, byHost });
  },
  markSeen: (sessionId, updatedAt) => {
    const prev = get();
    if (prev.seenUpdatedAt[sessionId] === updatedAt) return;
    const seenUpdatedAt = { ...prev.seenUpdatedAt, [sessionId]: updatedAt };
    const baselineMs = prev.baselineMs ?? parseMs(updatedAt);
    const nextSlice: PersistedReadState = { baselineMs, seenUpdatedAt };
    const byHost = { ...prev.byHost, [bucketKey(prev.hostInstanceId)]: nextSlice };
    saveState({
      v: 2,
      activeHostId: prev.hostInstanceId,
      legacyMigrated: prev.legacyMigrated,
      byHost,
    });
    set({ baselineMs, seenUpdatedAt, byHost });
  },
  resetForTests: () => {
    removePersistedState();
    set({
      hostInstanceId: null,
      legacyMigrated: true,
      byHost: {},
      baselineMs: null,
      seenUpdatedAt: {},
    });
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
