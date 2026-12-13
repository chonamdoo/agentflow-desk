import { create } from "zustand";
import { serverOrigin } from "@/lib/api";
import { useConnectionStore } from "./connection";

export interface BotDraftScope {
  readonly host: string;
  readonly account: string;
  readonly target: string;
}

export interface BotDraftEntry {
  readonly text: string;
  readonly caret: number;
  readonly wasFocused: boolean;
  readonly attachments: readonly string[];
  readonly generation: number;
}

export interface BotDraftSubmitToken {
  readonly authEpoch: number;
  readonly generation: number;
  readonly text: string;
  readonly caret: number;
  readonly attachments: readonly string[];
}

const EMPTY_ATTACHMENTS: readonly string[] = Object.freeze([]);

export function botDraftKey(scope: BotDraftScope): string {
  return JSON.stringify([scope.host, scope.account, scope.target]);
}

export function resolveBotDraftHost(hostInstanceId?: string | null, origin = serverOrigin): string {
  return `${origin}|${hostInstanceId ?? "local"}`;
}

export function resolveBotDraftAccount(auth: string, accountScope?: string | null): string | null {
  if (auth === "unauthorized") return null;
  return accountScope ?? "default";
}

export function resolveBotDraftScope(
  botId: string,
  opts?: { readonly host?: string; readonly account?: string | null },
): BotDraftScope | null {
  const conn = useConnectionStore.getState();
  const account =
    opts?.account !== undefined
      ? opts.account
      : resolveBotDraftAccount(conn.auth, conn.accountScope);
  if (!account) return null;
  const host = opts?.host ?? resolveBotDraftHost(conn.hostInstanceId);
  return {
    host,
    account,
    target: `bot:${botId}`,
  };
}

interface BotDraftStoreState {
  authEpoch: number;
  entries: Record<string, BotDraftEntry>;
  getDraft: (scope: BotDraftScope | null) => BotDraftEntry | undefined;
  setDraft: (
    scope: BotDraftScope | null,
    text: string,
    caret?: number,
    attachments?: readonly string[],
  ) => number;
  setDraftCaret: (scope: BotDraftScope | null, caret: number) => void;
  setDraftFocus: (scope: BotDraftScope | null, wasFocused: boolean) => void;
  clearDraft: (scope: BotDraftScope | null) => number;
  beginSubmit: (scope: BotDraftScope | null) => BotDraftSubmitToken | null;
  restoreFailedSubmit: (scope: BotDraftScope | null, token: BotDraftSubmitToken | null) => boolean;
  rekeyScopeSegment: (segment: "host" | "account", fromValue: string, toValue: string) => void;
  purgeAll: () => void;
}

export const useBotDraftStore = create<BotDraftStoreState>()((set, get) => ({
  authEpoch: 1,
  entries: {},
  getDraft: (scope) => {
    if (!scope?.account) return undefined;
    return get().entries[botDraftKey(scope)];
  },
  setDraft: (scope, text, caret, attachments) => {
    if (!scope?.account) return 0;
    if (useConnectionStore.getState().auth === "unauthorized") return 0;
    const key = botDraftKey(scope);
    const prev = get().entries[key];
    const nextGeneration = (prev?.generation ?? 0) + 1;
    const nextCaret = caret ?? prev?.caret ?? text.length;
    const nextAttachments = attachments ?? prev?.attachments ?? EMPTY_ATTACHMENTS;
    set((state) => ({
      entries: {
        ...state.entries,
        [key]: {
          text,
          caret: Math.min(Math.max(0, nextCaret), text.length),
          wasFocused: prev?.wasFocused ?? false,
          attachments: nextAttachments,
          generation: nextGeneration,
        },
      },
    }));
    return nextGeneration;
  },
  setDraftCaret: (scope, caret) => {
    if (!scope?.account) return;
    if (useConnectionStore.getState().auth === "unauthorized") return;
    const key = botDraftKey(scope);
    const prev = get().entries[key];
    const text = prev?.text ?? "";
    const clamped = Math.min(Math.max(0, caret), text.length);
    if (prev && prev.caret === clamped) return;
    set((state) => ({
      entries: {
        ...state.entries,
        [key]: {
          text,
          caret: clamped,
          wasFocused: prev?.wasFocused ?? false,
          attachments: prev?.attachments ?? EMPTY_ATTACHMENTS,
          generation: prev?.generation ?? 0,
        },
      },
    }));
  },
  setDraftFocus: (scope, wasFocused) => {
    if (!scope?.account) return;
    if (useConnectionStore.getState().auth === "unauthorized") return;
    const key = botDraftKey(scope);
    const prev = get().entries[key];
    if (!prev && !wasFocused) return;
    if (prev && prev.wasFocused === wasFocused) return;
    set((state) => ({
      entries: {
        ...state.entries,
        [key]: {
          text: prev?.text ?? "",
          caret: prev?.caret ?? 0,
          wasFocused,
          attachments: prev?.attachments ?? EMPTY_ATTACHMENTS,
          generation: prev?.generation ?? 0,
        },
      },
    }));
  },
  clearDraft: (scope) => {
    if (!scope?.account) return 0;
    if (useConnectionStore.getState().auth === "unauthorized") return 0;
    const key = botDraftKey(scope);
    const prev = get().entries[key];
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((state) => ({
      entries: {
        ...state.entries,
        [key]: {
          text: "",
          caret: 0,
          wasFocused: prev?.wasFocused ?? false,
          attachments: EMPTY_ATTACHMENTS,
          generation: nextGeneration,
        },
      },
    }));
    return nextGeneration;
  },
  beginSubmit: (scope) => {
    if (!scope?.account) return null;
    if (useConnectionStore.getState().auth === "unauthorized") return null;
    const state = get();
    const key = botDraftKey(scope);
    const prev = state.entries[key];
    const text = prev?.text ?? "";
    const caret = prev?.caret ?? text.length;
    const attachments = prev?.attachments ?? EMPTY_ATTACHMENTS;
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: {
          text: "",
          caret: 0,
          wasFocused: prev?.wasFocused ?? false,
          attachments: EMPTY_ATTACHMENTS,
          generation: nextGeneration,
        },
      },
    }));
    return {
      authEpoch: state.authEpoch,
      generation: nextGeneration,
      text,
      caret,
      attachments,
    };
  },
  restoreFailedSubmit: (scope, token) => {
    if (!scope?.account || !token) return false;
    if (useConnectionStore.getState().auth === "unauthorized") return false;
    const state = get();
    if (state.authEpoch !== token.authEpoch) return false;
    const key = botDraftKey(scope);
    const current = state.entries[key];
    if (!current || current.generation !== token.generation) return false;
    if (current.text.length > 0 || current.attachments.length > 0) return false;
    const restoredGeneration = current.generation + 1;
    set((latest) => ({
      entries: {
        ...latest.entries,
        [key]: {
          text: token.text,
          caret: Math.min(Math.max(0, token.caret), token.text.length),
          wasFocused: current.wasFocused,
          attachments: token.attachments,
          generation: restoredGeneration,
        },
      },
    }));
    return true;
  },
  rekeyScopeSegment: (segment, fromValue, toValue) => {
    if (fromValue === toValue) return;
    const current = get().entries;
    const next: Record<string, BotDraftEntry> = {};
    let changed = false;
    for (const [rawKey, entry] of Object.entries(current)) {
      const parsed = JSON.parse(rawKey) as [string, string, string];
      const idx = segment === "host" ? 0 : 1;
      if (parsed[idx] === fromValue) {
        parsed[idx] = toValue;
        const targetKey = JSON.stringify(parsed);
        next[targetKey] = current[targetKey] ?? entry;
        changed = true;
      } else {
        next[rawKey] = entry;
      }
    }
    if (changed) {
      set({ entries: next });
    }
  },
  purgeAll: () =>
    set((state) => ({
      authEpoch: state.authEpoch + 1,
      entries: {},
    })),
}));

useConnectionStore.subscribe((next, prev) => {
  if (next.auth === "unauthorized") {
    useBotDraftStore.getState().purgeAll();
    return;
  }
  if (prev.auth === "ok" && next.auth !== "ok") {
    useBotDraftStore.getState().purgeAll();
    return;
  }
  if (prev.hostInstanceId !== next.hostInstanceId) {
    if (prev.hostInstanceId === null && next.hostInstanceId !== null) {
      useBotDraftStore
        .getState()
        .rekeyScopeSegment(
          "host",
          resolveBotDraftHost(null),
          resolveBotDraftHost(next.hostInstanceId),
        );
    } else {
      useBotDraftStore.getState().purgeAll();
      return;
    }
  }
  if (prev.accountScope !== next.accountScope) {
    if (prev.accountScope === null && next.accountScope !== null) {
      useBotDraftStore.getState().rekeyScopeSegment("account", "default", next.accountScope);
    } else {
      useBotDraftStore.getState().purgeAll();
    }
  }
});
