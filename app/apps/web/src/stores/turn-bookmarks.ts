import { create } from "zustand";
import { type DraftScope, useConnectionStore } from "./connection";

const STORAGE_PREFIX = "nara-turn-bookmarks-v1/";

export type TurnBookmarkScope =
  | { readonly kind: "session"; readonly sessionId: string; readonly threadId: string }
  | { readonly kind: "bot"; readonly botId: string; readonly conversationId: string }
  | { readonly kind: "room"; readonly roomId: string };

export type TurnBookmarkTarget =
  | { readonly kind: "turn"; readonly turnId: string }
  | { readonly kind: "message"; readonly messageId: string };

export interface TurnBookmarkRef {
  readonly scope: TurnBookmarkScope;
  readonly target: TurnBookmarkTarget;
}

export interface TurnBookmarkRecord {
  readonly version: 1;
  readonly profileId: string;
  readonly scope: TurnBookmarkScope;
  readonly target: TurnBookmarkTarget;
  readonly savedAtMs: number;
}

export type TurnBookmarkToggleResult =
  | { readonly ok: true; readonly bookmarked: boolean }
  | { readonly ok: false; readonly reason: "locked" | "busy" | "failed" };

interface TurnBookmarksStoreState {
  profileId: string | null;
  locked: boolean;
  keys: Record<string, true>;
  pending: Record<string, "saving" | "removing">;
  syncScope: (scope: DraftScope | null, authOk: boolean, forceReindex?: boolean) => void;
  has: (ref: TurnBookmarkRef | null | undefined) => boolean;
  toggle: (ref: TurnBookmarkRef) => TurnBookmarkToggleResult;
  deleteSession: (sessionId: string) => number;
  deleteBot: (botId: string, conversationId?: string) => number;
  deleteRoom: (roomId: string, explicitProfileId?: string | null) => number;
  applyStorageEvent: (key: string | null, newValue: string | null) => void;
  resetForTests: () => void;
}

function getStorage(): Storage | null {
  try {
    return typeof window !== "undefined" ? window.localStorage : null;
  } catch {
    return null;
  }
}

function hashSegment(input: string, seed: number): string {
  let h = seed >>> 0;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

export function deriveProfileId(scope: DraftScope | null, authOk: boolean): string | null {
  if (!authOk || !scope) return null;
  const origin = scope.origin.trim();
  const hostEnvironmentId = scope.hostEnvironmentId.trim();
  if (!origin || !hostEnvironmentId) return null;
  const canonical = JSON.stringify([
    origin,
    hostEnvironmentId,
    scope.accountScope ?? null,
    scope.deviceId ?? null,
  ]);
  return [
    "p",
    hashSegment(canonical, 0x811c9dc5),
    hashSegment(canonical, 0x9e3779b9),
    hashSegment(canonical, 0x85ebca6b),
    hashSegment(canonical, 0xc2b2ae35),
  ].join("-");
}

function bookmarkKeyParts(profileId: string, ref: TurnBookmarkRef): string[] {
  const scopePart =
    ref.scope.kind === "session"
      ? ["session", ref.scope.sessionId, ref.scope.threadId]
      : ref.scope.kind === "bot"
        ? ["bot", ref.scope.botId, ref.scope.conversationId]
        : ["room", ref.scope.roomId];
  const targetPart =
    ref.target.kind === "turn" ? ["turn", ref.target.turnId] : ["message", ref.target.messageId];
  return [profileId, ...scopePart, ...targetPart];
}

export function serializeBookmarkKey(profileId: string, ref: TurnBookmarkRef): string {
  return JSON.stringify(bookmarkKeyParts(profileId, ref));
}

export function formatTurnBookmarkScopeKey(scope: TurnBookmarkScope): string {
  if (scope.kind === "session") return `session:${scope.sessionId}:${scope.threadId}`;
  if (scope.kind === "bot") return `bot:${scope.botId}:${scope.conversationId}`;
  return `room:${scope.roomId}`;
}

function storageKeyFor(serializedKey: string): string {
  return `${STORAGE_PREFIX}${serializedKey}`;
}

function parseBookmarkKeyParts(raw: string): string[] | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed) || parsed.some((part) => typeof part !== "string")) return null;
    if ((parsed[1] === "session" || parsed[1] === "bot") && parsed.length === 6) {
      return parsed as string[];
    }
    if (parsed[1] === "room" && parsed.length === 5) {
      return parsed as string[];
    }
    return null;
  } catch {
    return null;
  }
}

function isValidRecordV1(raw: string | null): TurnBookmarkRecord | "future" | null {
  if (!raw) return null;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return null;
    const obj = parsed as Record<string, unknown>;
    if (typeof obj.version === "number" && obj.version > 1) return "future";
    if (obj.version !== 1 || typeof obj.profileId !== "string") return null;
    if (!obj.scope || typeof obj.scope !== "object") return null;
    if (!obj.target || typeof obj.target !== "object") return null;
    if (typeof obj.savedAtMs !== "number" || !Number.isFinite(obj.savedAtMs)) return null;
    return parsed as TurnBookmarkRecord;
  } catch {
    return null;
  }
}

function indexKeysForProfile(profileId: string): Record<string, true> {
  const storage = getStorage();
  const next: Record<string, true> = {};
  if (!storage) return next;
  try {
    for (let i = 0; i < storage.length; i++) {
      const fullKey = storage.key(i);
      if (!fullKey?.startsWith(STORAGE_PREFIX)) continue;
      const serialized = fullKey.slice(STORAGE_PREFIX.length);
      const parts = parseBookmarkKeyParts(serialized);
      if (!parts || parts[0] !== profileId) continue;
      const parsed = isValidRecordV1(storage.getItem(fullKey));
      if (parsed && parsed !== "future" && parsed.profileId === profileId) {
        next[serialized] = true;
      }
    }
  } catch {
    return next;
  }
  return next;
}

const deleteEpochs = new Map<string, number>();

type BookmarkScopeKind = TurnBookmarkScope["kind"];

function scopeDeletePrefix(profileId: string, scopeKind: BookmarkScopeKind, id: string): string {
  return `${profileId}:${scopeKind}:${id}`;
}

function currentConnectionProfile(): string | null {
  const conn = useConnectionStore.getState();
  return deriveProfileId(conn.draftScope, conn.auth === "ok");
}

function refDeleteId(ref: TurnBookmarkRef): { kind: BookmarkScopeKind; id: string } {
  if (ref.scope.kind === "session") return { kind: "session", id: ref.scope.sessionId };
  if (ref.scope.kind === "bot") return { kind: "bot", id: ref.scope.botId };
  return { kind: "room", id: ref.scope.roomId };
}

function deleteMatchingBookmarks(
  set: (
    partial:
      | Partial<TurnBookmarksStoreState>
      | ((prev: TurnBookmarksStoreState) => Partial<TurnBookmarksStoreState>),
  ) => void,
  get: () => TurnBookmarksStoreState,
  kind: BookmarkScopeKind,
  ownerId: string,
  matches: (profileId: string, parts: string[] | null) => boolean,
  explicitProfileId?: string | null,
): number {
  const profileId =
    explicitProfileId !== undefined ? explicitProfileId : resolveLiveProfileState(set, get);
  if (!profileId || !ownerId) return 0;
  const epochKey = scopeDeletePrefix(profileId, kind, ownerId);
  deleteEpochs.set(epochKey, (deleteEpochs.get(epochKey) ?? 0) + 1);
  const storage = getStorage();
  const toRemove = new Set<string>();
  for (const serialized of Object.keys(get().keys)) {
    if (matches(profileId, parseBookmarkKeyParts(serialized))) toRemove.add(serialized);
  }
  if (storage) {
    try {
      for (let i = 0; i < storage.length; i++) {
        const fullKey = storage.key(i);
        if (!fullKey?.startsWith(STORAGE_PREFIX)) continue;
        const serialized = fullKey.slice(STORAGE_PREFIX.length);
        if (matches(profileId, parseBookmarkKeyParts(serialized))) toRemove.add(serialized);
      }
      for (const serialized of toRemove) {
        storage.removeItem(`${STORAGE_PREFIX}${serialized}`);
      }
    } catch {
      return 0;
    }
  }
  if (toRemove.size > 0 && get().profileId === profileId) {
    set((prev) => {
      const nextKeys = { ...prev.keys };
      const nextPending = { ...prev.pending };
      for (const serialized of toRemove) {
        delete nextKeys[serialized];
        delete nextPending[serialized];
      }
      return { keys: nextKeys, pending: nextPending };
    });
  }
  return toRemove.size;
}

function resolveLiveProfileState(
  set: (partial: Partial<TurnBookmarksStoreState>) => void,
  get: () => TurnBookmarksStoreState,
): string | null {
  const liveProfile = currentConnectionProfile();
  const prev = get();
  if (prev.profileId !== liveProfile || prev.locked !== (liveProfile === null)) {
    if (!liveProfile) {
      set({ profileId: null, locked: true, keys: {}, pending: {} });
    } else {
      set({
        profileId: liveProfile,
        locked: false,
        keys: indexKeysForProfile(liveProfile),
        pending: {},
      });
    }
  }
  return liveProfile;
}

export const useTurnBookmarksStore = create<TurnBookmarksStoreState>((set, get) => ({
  profileId: null,
  locked: true,
  keys: {},
  pending: {},
  syncScope: (scope, authOk, forceReindex = false) => {
    const nextProfile = deriveProfileId(scope, authOk);
    const prev = get();
    if (!forceReindex && prev.profileId === nextProfile && prev.locked === (nextProfile === null)) {
      return;
    }
    if (!nextProfile) {
      set({ profileId: null, locked: true, keys: {}, pending: {} });
      return;
    }
    set({
      profileId: nextProfile,
      locked: false,
      keys: indexKeysForProfile(nextProfile),
      pending: {},
    });
  },
  has: (ref) => {
    if (!ref) return false;
    const state = get();
    if (!state.profileId || state.locked) return false;
    return Boolean(state.keys[serializeBookmarkKey(state.profileId, ref)]);
  },
  toggle: (ref) => {
    const state = get();
    const profileId = state.profileId;
    if (!profileId || state.locked) return { ok: false, reason: "locked" };
    const storage = getStorage();
    if (!storage) return { ok: false, reason: "failed" };
    const serialized = serializeBookmarkKey(profileId, ref);
    if (state.pending[serialized]) return { ok: false, reason: "busy" };
    const fullKey = storageKeyFor(serialized);
    const existingRaw = (() => {
      try {
        return storage.getItem(fullKey);
      } catch {
        return null;
      }
    })();
    if (isValidRecordV1(existingRaw) === "future") return { ok: false, reason: "failed" };
    const currentlyBookmarked = Boolean(state.keys[serialized]);
    const nextState = currentlyBookmarked ? "removing" : "saving";
    const owner = refDeleteId(ref);
    const epochKey = scopeDeletePrefix(profileId, owner.kind, owner.id);
    const startEpoch = deleteEpochs.get(epochKey) ?? 0;

    set((prev) => ({ pending: { ...prev.pending, [serialized]: nextState } }));
    try {
      if (currentlyBookmarked) {
        storage.removeItem(fullKey);
      } else {
        const record: TurnBookmarkRecord = {
          version: 1,
          profileId,
          scope: ref.scope,
          target: ref.target,
          savedAtMs: Date.now(),
        };
        storage.setItem(fullKey, JSON.stringify(record));
      }
      if ((deleteEpochs.get(epochKey) ?? 0) !== startEpoch || get().profileId !== profileId) {
        try {
          storage.removeItem(fullKey);
        } catch {
          return { ok: false, reason: "failed" };
        }
        set((prev) => {
          const nextPending = { ...prev.pending };
          delete nextPending[serialized];
          return { pending: nextPending };
        });
        return { ok: false, reason: "failed" };
      }
      set((prev) => {
        const nextKeys = { ...prev.keys };
        const nextPending = { ...prev.pending };
        delete nextPending[serialized];
        if (currentlyBookmarked) delete nextKeys[serialized];
        else nextKeys[serialized] = true;
        return { keys: nextKeys, pending: nextPending };
      });
      return { ok: true, bookmarked: !currentlyBookmarked };
    } catch {
      set((prev) => {
        const nextPending = { ...prev.pending };
        delete nextPending[serialized];
        return { pending: nextPending };
      });
      return { ok: false, reason: "failed" };
    }
  },
  deleteSession: (sessionId) =>
    deleteMatchingBookmarks(set, get, "session", sessionId, (profileId, parts) =>
      Boolean(parts && parts[0] === profileId && parts[1] === "session" && parts[2] === sessionId),
    ),
  deleteBot: (botId, conversationId) =>
    deleteMatchingBookmarks(set, get, "bot", botId, (profileId, parts) =>
      Boolean(
        parts &&
          parts[0] === profileId &&
          parts[1] === "bot" &&
          parts[2] === botId &&
          (conversationId === undefined || parts[3] === conversationId),
      ),
    ),
  deleteRoom: (roomId, explicitProfileId) =>
    deleteMatchingBookmarks(
      set,
      get,
      "room",
      roomId,
      (profileId, parts) =>
        Boolean(parts && parts[0] === profileId && parts[1] === "room" && parts[2] === roomId),
      explicitProfileId,
    ),
  applyStorageEvent: (key, newValue) => {
    const profileId = get().profileId;
    if (!profileId) return;
    if (key === null) {
      set({ keys: indexKeysForProfile(profileId) });
      return;
    }
    if (!key.startsWith(STORAGE_PREFIX)) return;
    const serialized = key.slice(STORAGE_PREFIX.length);
    const parts = parseBookmarkKeyParts(serialized);
    if (!parts || parts[0] !== profileId) return;
    const parsed = isValidRecordV1(newValue);
    set((prev) => {
      const nextKeys = { ...prev.keys };
      if (parsed && parsed !== "future" && parsed.profileId === profileId) {
        nextKeys[serialized] = true;
      } else if (parsed === null) {
        delete nextKeys[serialized];
      }
      return { keys: nextKeys };
    });
  },
  resetForTests: () => {
    deleteEpochs.clear();
    set({ profileId: null, locked: true, keys: {}, pending: {} });
  },
}));

let mountCount = 0;

function onStorageEvent(event: StorageEvent): void {
  useTurnBookmarksStore.getState().applyStorageEvent(event.key, event.newValue);
}

useConnectionStore.subscribe((next, prev) => {
  if (next.draftScope === prev.draftScope && next.auth === prev.auth) return;
  useTurnBookmarksStore.getState().syncScope(next.draftScope, next.auth === "ok", true);
});

export function bindTurnBookmarksSync(): () => void {
  const wasIdle = mountCount === 0;
  mountCount += 1;
  if (wasIdle) {
    const conn = useConnectionStore.getState();
    useTurnBookmarksStore.getState().syncScope(conn.draftScope, conn.auth === "ok", true);
    if (typeof window !== "undefined") {
      window.addEventListener("storage", onStorageEvent);
    }
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    mountCount = Math.max(0, mountCount - 1);
    if (mountCount === 0 && typeof window !== "undefined") {
      window.removeEventListener("storage", onStorageEvent);
    }
  };
}
