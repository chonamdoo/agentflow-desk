import { create } from "zustand";
import { isSameBotTurnMessageId } from "@/components/bots/bot-chat-progress";
import { compareBotChatMessages, isBotChatRowTerminal } from "@/components/bots/bot-chat-state";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { serverOrigin } from "@/lib/api";
import { sameDraftScope, useComposerDraftAuthEpoch } from "./composer-draft-storage";
import { useConnectionStore } from "./connection";

export type BotConversationStopState = "requested" | "accepted";

export interface BotConversationStopEntry {
  readonly token: number;
  readonly authEpoch: number;
  readonly host: string;
  readonly account: string;
  readonly botId: string;
  readonly conversationId: string;
  readonly messageId: string | null;
  readonly baselineMessageId: string | null;
  readonly state: BotConversationStopState;
}

export interface BotConversationStopHandle {
  readonly token: number;
  readonly scopeKey: string;
  readonly authEpoch: number;
  readonly host: string;
  readonly account: string;
  readonly botId: string;
  readonly conversationId: string;
  readonly messageId: string | null;
}

type StopEntryRecord = Readonly<Record<string, BotConversationStopEntry>>;

let nextStopToken = 1;
const rekeyedScopeMap = new Map<string, string>();

export function resolveBotStopHost(hostInstanceId?: string | null, origin = serverOrigin): string {
  return `${origin}|${hostInstanceId ?? "local"}`;
}

function resolveCurrentAccount(accountScope: string | null): string {
  return accountScope ?? "default";
}

function buildBotStopScopeKey(
  host: string,
  account: string,
  botId: string,
  conversationId: string,
): string {
  return JSON.stringify([host, account, botId, conversationId]);
}

function resolveCurrentScopeKey(scopeKey: string): string {
  let cursor = scopeKey;
  let hops = 0;
  while (rekeyedScopeMap.has(cursor) && hops < 4) {
    const next = rekeyedScopeMap.get(cursor);
    if (!next || next === cursor) break;
    cursor = next;
    hops += 1;
  }
  return cursor;
}

function resolveScopeFromConnection(botId: string, conversationId: string) {
  const conn = useConnectionStore.getState();
  if (conn.auth === "unauthorized") return null;
  const trimmedBotId = botId.trim();
  const trimmedConversationId = conversationId.trim();
  if (!trimmedBotId || !trimmedConversationId) return null;
  const host = resolveBotStopHost(conn.hostInstanceId);
  const account = resolveCurrentAccount(conn.accountScope);
  const scopeKey = buildBotStopScopeKey(host, account, trimmedBotId, trimmedConversationId);
  return {
    host,
    account,
    botId: trimmedBotId,
    conversationId: trimmedConversationId,
    scopeKey,
  };
}

export function isBotStopEntryLockedForTurn(
  entry: BotConversationStopEntry | null | undefined,
  activeMessageId: string | null,
): boolean {
  if (!entry) return false;
  if (!entry.messageId) return true;
  const trimmedActive = activeMessageId?.trim() ?? "";
  if (!trimmedActive) return false;
  return isSameBotTurnMessageId(entry.messageId, trimmedActive);
}

function entryMatchesScope(
  entry: BotConversationStopEntry,
  authEpoch: number,
  host: string,
  account: string,
  botId: string,
  conversationId: string,
): boolean {
  return (
    entry.authEpoch === authEpoch &&
    entry.host === host &&
    entry.account === account &&
    entry.botId === botId &&
    entry.conversationId === conversationId
  );
}

function sameMessageId(a: string | null, b: string | null): boolean {
  if (!a || !b) return false;
  return isSameBotTurnMessageId(a, b);
}

function latestAssistantRow(
  rows: readonly BotChatMessageRow[],
  botId: string,
  conversationId: string,
): BotChatMessageRow | null {
  const assistantRows = rows.filter(
    (row) =>
      row.role === "assistant" && row.botId === botId && row.conversationId === conversationId,
  );
  if (assistantRows.length === 0) return null;
  assistantRows.sort(compareBotChatMessages);
  return assistantRows.at(-1) ?? null;
}

interface BotConversationStopStoreState {
  authEpoch: number;
  entries: StopEntryRecord;
  beginStop: (
    botId: string,
    conversationId: string,
    messageId: string | null,
    baselineMessageId?: string | null,
  ) => BotConversationStopHandle | null;
  acceptStop: (handle: BotConversationStopHandle) => boolean;
  releaseStopOnFailure: (handle: BotConversationStopHandle) => boolean;
  observeActiveTurn: (botId: string, conversationId: string, messageId: string) => void;
  recordTerminal: (botId: string, conversationId: string, messageId: string) => void;
  reconcileTranscript: (
    botId: string,
    conversationId: string,
    rows: readonly BotChatMessageRow[],
  ) => void;
  isLocked: (botId: string, conversationId: string, activeMessageId: string | null) => boolean;
  getEntry: (botId: string, conversationId: string) => BotConversationStopEntry | null;
  rekeyHostSegment: (fromHost: string, toHost: string) => void;
  purgeAll: () => void;
}

export const useBotConversationStopStore = create<BotConversationStopStoreState>()((set, get) => ({
  authEpoch: 1,
  entries: {},
  beginStop: (botId, conversationId, messageId, baselineMessageId = null) => {
    const scope = resolveScopeFromConnection(botId, conversationId);
    if (!scope) return null;
    const state = get();
    const trimmedMessageId = messageId?.trim() || null;
    const trimmedBaseline = baselineMessageId?.trim() || null;
    const existing = state.entries[scope.scopeKey];
    if (existing && existing.authEpoch === state.authEpoch) {
      if (isBotStopEntryLockedForTurn(existing, trimmedMessageId)) {
        return null;
      }
    }
    const token = nextStopToken++;
    const nextEntry: BotConversationStopEntry = {
      token,
      authEpoch: state.authEpoch,
      host: scope.host,
      account: scope.account,
      botId: scope.botId,
      conversationId: scope.conversationId,
      messageId: trimmedMessageId,
      baselineMessageId: trimmedMessageId ? null : trimmedBaseline,
      state: "requested",
    };
    set((prev) => ({
      entries: {
        ...prev.entries,
        [scope.scopeKey]: nextEntry,
      },
    }));
    return {
      token,
      scopeKey: scope.scopeKey,
      authEpoch: nextEntry.authEpoch,
      host: nextEntry.host,
      account: nextEntry.account,
      botId: nextEntry.botId,
      conversationId: nextEntry.conversationId,
      messageId: nextEntry.messageId,
    };
  },
  acceptStop: (handle) => {
    if (useConnectionStore.getState().auth === "unauthorized") return false;
    const state = get();
    if (handle.authEpoch !== state.authEpoch) return false;
    const key = resolveCurrentScopeKey(handle.scopeKey);
    const existing = state.entries[key];
    if (!existing) return false;
    if (
      existing.token !== handle.token ||
      existing.authEpoch !== state.authEpoch ||
      existing.botId !== handle.botId ||
      existing.conversationId !== handle.conversationId
    ) {
      return false;
    }
    if (existing.state === "accepted") return true;
    set((prev) => {
      const current = prev.entries[key];
      if (!current || current.token !== handle.token || current.authEpoch !== prev.authEpoch) {
        return prev;
      }
      return {
        entries: {
          ...prev.entries,
          [key]: { ...current, state: "accepted" },
        },
      };
    });
    return true;
  },
  releaseStopOnFailure: (handle) => {
    const state = get();
    if (handle.authEpoch !== state.authEpoch) return false;
    const key = resolveCurrentScopeKey(handle.scopeKey);
    const existing = state.entries[key];
    if (!existing) return false;
    if (existing.token !== handle.token || existing.authEpoch !== state.authEpoch) {
      return false;
    }
    set((prev) => {
      const current = prev.entries[key];
      if (!current || current.token !== handle.token || current.authEpoch !== prev.authEpoch) {
        return prev;
      }
      const next = { ...prev.entries };
      delete next[key];
      return { entries: next };
    });
    return true;
  },
  observeActiveTurn: (botId, conversationId, messageId) => {
    const trimmedMessageId = messageId.trim();
    if (!trimmedMessageId) return;
    const scope = resolveScopeFromConnection(botId, conversationId);
    if (!scope) return;
    const state = get();
    const existing = state.entries[scope.scopeKey];
    if (
      !existing ||
      !entryMatchesScope(
        existing,
        state.authEpoch,
        scope.host,
        scope.account,
        scope.botId,
        scope.conversationId,
      )
    ) {
      return;
    }
    if (!existing.messageId) {
      if (
        existing.baselineMessageId &&
        sameMessageId(existing.baselineMessageId, trimmedMessageId)
      ) {
        return;
      }
      set((prev) => {
        const current = prev.entries[scope.scopeKey];
        if (!current || current.token !== existing.token || current.messageId) return prev;
        return {
          entries: {
            ...prev.entries,
            [scope.scopeKey]: { ...current, messageId: trimmedMessageId, baselineMessageId: null },
          },
        };
      });
      return;
    }
    if (!isSameBotTurnMessageId(existing.messageId, trimmedMessageId)) {
      set((prev) => {
        const current = prev.entries[scope.scopeKey];
        if (!current || current.token !== existing.token) return prev;
        const next = { ...prev.entries };
        delete next[scope.scopeKey];
        return { entries: next };
      });
    }
  },
  recordTerminal: (botId, conversationId, messageId) => {
    const trimmedBotId = botId.trim();
    const trimmedConversationId = conversationId.trim();
    const trimmedMessageId = messageId.trim();
    if (!trimmedBotId || !trimmedMessageId) return;
    const conn = useConnectionStore.getState();
    if (conn.auth === "unauthorized") return;
    const host = resolveBotStopHost(conn.hostInstanceId);
    const account = resolveCurrentAccount(conn.accountScope);
    const state = get();
    const keysToDelete: string[] = [];
    for (const [key, entry] of Object.entries(state.entries)) {
      if (
        entry.authEpoch !== state.authEpoch ||
        entry.host !== host ||
        entry.account !== account ||
        entry.botId !== trimmedBotId
      ) {
        continue;
      }
      if (trimmedConversationId && entry.conversationId !== trimmedConversationId) {
        continue;
      }
      if (entry.messageId) {
        if (isSameBotTurnMessageId(entry.messageId, trimmedMessageId)) {
          keysToDelete.push(key);
        }
        continue;
      }
      if (
        trimmedConversationId &&
        !(entry.baselineMessageId && sameMessageId(entry.baselineMessageId, trimmedMessageId))
      ) {
        keysToDelete.push(key);
      }
    }
    if (keysToDelete.length === 0) return;
    set((prev) => {
      const next = { ...prev.entries };
      let changed = false;
      for (const key of keysToDelete) {
        if (key in next) {
          delete next[key];
          changed = true;
        }
      }
      return changed ? { entries: next } : prev;
    });
  },
  reconcileTranscript: (botId, conversationId, rows) => {
    if (rows.length === 0) return;
    const scope = resolveScopeFromConnection(botId, conversationId);
    if (!scope) return;
    const state = get();
    const existing = state.entries[scope.scopeKey];
    if (
      !existing ||
      !entryMatchesScope(
        existing,
        state.authEpoch,
        scope.host,
        scope.account,
        scope.botId,
        scope.conversationId,
      )
    ) {
      return;
    }
    const assistantRows = rows.filter(
      (row) =>
        row.role === "assistant" &&
        row.botId === scope.botId &&
        row.conversationId === scope.conversationId,
    );
    if (assistantRows.length === 0) return;
    if (!existing.messageId) {
      const latest = latestAssistantRow(assistantRows, scope.botId, scope.conversationId);
      if (!latest) return;
      if (
        existing.baselineMessageId &&
        sameMessageId(existing.baselineMessageId, latest.messageId)
      ) {
        return;
      }
      if (isBotChatRowTerminal(latest)) {
        set((prev) => {
          const current = prev.entries[scope.scopeKey];
          if (!current || current.token !== existing.token) return prev;
          const next = { ...prev.entries };
          delete next[scope.scopeKey];
          return { entries: next };
        });
      } else {
        set((prev) => {
          const current = prev.entries[scope.scopeKey];
          if (!current || current.token !== existing.token || current.messageId) return prev;
          return {
            entries: {
              ...prev.entries,
              [scope.scopeKey]: {
                ...current,
                messageId: latest.messageId,
                baselineMessageId: null,
              },
            },
          };
        });
      }
      return;
    }
    const targetMessageId = existing.messageId;
    const matchedRows = assistantRows.filter((row) =>
      isSameBotTurnMessageId(targetMessageId, row.messageId),
    );
    if (matchedRows.length > 0) {
      if (matchedRows.some((row) => isBotChatRowTerminal(row))) {
        set((prev) => {
          const current = prev.entries[scope.scopeKey];
          if (!current || current.token !== existing.token) return prev;
          const next = { ...prev.entries };
          delete next[scope.scopeKey];
          return { entries: next };
        });
        return;
      }
      const sorted = [...assistantRows].sort(compareBotChatMessages);
      const matchedIds = new Set(matchedRows.map((row) => row.messageId));
      let lastMatchedIndex = -1;
      for (let i = 0; i < sorted.length; i += 1) {
        const row = sorted[i];
        if (row && matchedIds.has(row.messageId)) {
          lastMatchedIndex = i;
        }
      }
      const hasNewerTurn = sorted
        .slice(lastMatchedIndex + 1)
        .some((row) => !isSameBotTurnMessageId(targetMessageId, row.messageId));
      if (hasNewerTurn) {
        set((prev) => {
          const current = prev.entries[scope.scopeKey];
          if (!current || current.token !== existing.token) return prev;
          const next = { ...prev.entries };
          delete next[scope.scopeKey];
          return { entries: next };
        });
      }
      return;
    }
    const hasOtherActiveTurn = assistantRows.some(
      (row) =>
        !isSameBotTurnMessageId(targetMessageId, row.messageId) && !isBotChatRowTerminal(row),
    );
    if (hasOtherActiveTurn) {
      set((prev) => {
        const current = prev.entries[scope.scopeKey];
        if (!current || current.token !== existing.token) return prev;
        const next = { ...prev.entries };
        delete next[scope.scopeKey];
        return { entries: next };
      });
    }
  },
  isLocked: (botId, conversationId, activeMessageId) => {
    const scope = resolveScopeFromConnection(botId, conversationId);
    if (!scope) return false;
    const state = get();
    const entry = state.entries[scope.scopeKey];
    if (
      !entry ||
      !entryMatchesScope(
        entry,
        state.authEpoch,
        scope.host,
        scope.account,
        scope.botId,
        scope.conversationId,
      )
    ) {
      return false;
    }
    return isBotStopEntryLockedForTurn(entry, activeMessageId);
  },
  getEntry: (botId, conversationId) => {
    const scope = resolveScopeFromConnection(botId, conversationId);
    if (!scope) return null;
    const state = get();
    const entry = state.entries[scope.scopeKey];
    if (
      !entry ||
      !entryMatchesScope(
        entry,
        state.authEpoch,
        scope.host,
        scope.account,
        scope.botId,
        scope.conversationId,
      )
    ) {
      return null;
    }
    return entry;
  },
  rekeyHostSegment: (fromHost, toHost) => {
    if (fromHost === toHost) return;
    const current = get().entries;
    const next: Record<string, BotConversationStopEntry> = {};
    let changed = false;
    for (const [key, entry] of Object.entries(current)) {
      if (entry.host !== fromHost) {
        next[key] = entry;
        continue;
      }
      const nextKey = buildBotStopScopeKey(
        toHost,
        entry.account,
        entry.botId,
        entry.conversationId,
      );
      if (!(nextKey in next)) {
        next[nextKey] = { ...entry, host: toHost };
      }
      rekeyedScopeMap.set(key, nextKey);
      changed = true;
    }
    if (changed) {
      set({ entries: next });
    }
  },
  purgeAll: () => {
    rekeyedScopeMap.clear();
    set((prev) => ({
      authEpoch: prev.authEpoch + 1,
      entries: {},
    }));
  },
}));

export function useBotConversationStopLocked(
  botId: string | null,
  conversationId: string | null,
  activeMessageId: string | null,
): boolean {
  const auth = useConnectionStore((s) => s.auth);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  return useBotConversationStopStore((state) => {
    if (auth === "unauthorized" || !botId || !conversationId) return false;
    const trimmedBotId = botId.trim();
    const trimmedConversationId = conversationId.trim();
    if (!trimmedBotId || !trimmedConversationId) return false;
    const host = resolveBotStopHost(hostInstanceId);
    const account = resolveCurrentAccount(accountScope);
    const key = buildBotStopScopeKey(host, account, trimmedBotId, trimmedConversationId);
    const entry = state.entries[key];
    if (
      !entry ||
      !entryMatchesScope(entry, state.authEpoch, host, account, trimmedBotId, trimmedConversationId)
    ) {
      return false;
    }
    return isBotStopEntryLockedForTurn(entry, activeMessageId);
  });
}

useComposerDraftAuthEpoch.subscribe(() => {
  useBotConversationStopStore.getState().purgeAll();
});

useConnectionStore.subscribe((next, prev) => {
  if (next.auth === "unauthorized" || prev.auth === "unauthorized") {
    useBotConversationStopStore.getState().purgeAll();
    return;
  }
  if (prev.auth === "ok" && next.auth !== "ok") {
    useBotConversationStopStore.getState().purgeAll();
    return;
  }
  const hostChanged = prev.hostInstanceId !== next.hostInstanceId;
  const accountChanged = prev.accountScope !== next.accountScope;
  const draftScopeChanged =
    prev.draftScope !== null &&
    (next.draftScope === null || !sameDraftScope(prev.draftScope, next.draftScope));
  if (
    (hostChanged && (prev.hostInstanceId !== null || next.hostInstanceId === null)) ||
    accountChanged ||
    draftScopeChanged
  ) {
    useBotConversationStopStore.getState().purgeAll();
    return;
  }
  if (hostChanged && prev.hostInstanceId === null && next.hostInstanceId !== null) {
    useBotConversationStopStore
      .getState()
      .rekeyHostSegment(resolveBotStopHost(null), resolveBotStopHost(next.hostInstanceId));
  }
});
