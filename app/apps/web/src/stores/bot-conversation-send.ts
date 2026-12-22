import { create } from "zustand";
import {
  buildBotConversationScopeKey,
  createBotConversationScopeRekeyTracker,
  entryMatchesBotConversationScope,
  resolveBotConversationAccount,
  resolveBotConversationHost,
  resolveBotConversationScopeFromConnection,
  subscribeBotConversationAuthAndScope,
} from "./bot-conversation-scope";
import { useConnectionStore } from "./connection";

export type BotConversationSendState = "pending" | "failed";

export interface BotConversationSendEntry {
  readonly token: number;
  readonly authEpoch: number;
  readonly host: string;
  readonly account: string;
  readonly botId: string;
  readonly conversationId: string;
  readonly clientMessageId: string;
  readonly signature: string;
  readonly state: BotConversationSendState;
  readonly error: string | null;
}

export interface BotConversationSendHandle {
  readonly token: number;
  readonly scopeKey: string;
  readonly authEpoch: number;
  readonly host: string;
  readonly account: string;
  readonly botId: string;
  readonly conversationId: string;
  readonly clientMessageId: string;
}

type SendEntryRecord = Readonly<Record<string, BotConversationSendEntry>>;

let nextSendToken = 1;
const rekeyTracker = createBotConversationScopeRekeyTracker();

function normalizeSendConversationId(conversationId: string | null | undefined): string {
  return conversationId?.trim() ?? "";
}

function resolveSendScope(botId: string, conversationId: string | null | undefined) {
  return resolveBotConversationScopeFromConnection(
    botId,
    normalizeSendConversationId(conversationId),
    { allowEmptyConversation: true },
  );
}

export function buildBotSendSignature(input: {
  readonly botId: string;
  readonly conversationId: string | null | undefined;
  readonly text: string;
  readonly attachments?: readonly {
    readonly type: string;
    readonly name: string;
    readonly mediaType?: string;
    readonly path?: string;
    readonly data?: string;
  }[];
  readonly material?: {
    readonly projectId: string;
    readonly id: string;
    readonly kind: string;
    readonly sha256: string;
  };
  readonly modelSelection?: {
    readonly provider: string;
    readonly accountId: string;
    readonly model: string;
  } | null;
}): string {
  return JSON.stringify([
    input.botId.trim(),
    normalizeSendConversationId(input.conversationId),
    input.text,
    input.attachments?.map((att) => [
      att.type,
      att.name,
      att.mediaType ?? "",
      att.path ?? "",
      att.data ?? "",
    ]) ?? null,
    input.material
      ? [input.material.projectId, input.material.id, input.material.kind, input.material.sha256]
      : null,
    input.modelSelection
      ? [input.modelSelection.provider, input.modelSelection.accountId, input.modelSelection.model]
      : null,
  ]);
}

interface BotConversationSendStoreState {
  authEpoch: number;
  entries: SendEntryRecord;
  beginSend: (
    botId: string,
    conversationId: string | null | undefined,
    clientMessageId: string,
    signature: string,
  ) => BotConversationSendHandle | null;
  completeSend: (handle: BotConversationSendHandle) => boolean;
  failSend: (handle: BotConversationSendHandle, error: string | null) => boolean;
  resolveRetryClientMessageId: (
    botId: string,
    conversationId: string | null | undefined,
    signature: string,
  ) => string | null;
  isLocked: (botId: string, conversationId: string | null | undefined) => boolean;
  hasPendingSendForBot: (botId: string) => boolean;
  getError: (botId: string, conversationId: string | null | undefined) => string | null;
  getEntry: (
    botId: string,
    conversationId: string | null | undefined,
  ) => BotConversationSendEntry | null;
  rekeyDefaultConversation: (botId: string, toConversationId: string) => void;
  rekeyHostSegment: (fromHost: string, toHost: string) => void;
  purgeAll: () => void;
}

export const useBotConversationSendStore = create<BotConversationSendStoreState>()((set, get) => ({
  authEpoch: 1,
  entries: {},
  beginSend: (botId, conversationId, clientMessageId, signature) => {
    const scope = resolveSendScope(botId, conversationId);
    if (!scope) return null;
    const trimmedMessageId = clientMessageId.trim();
    if (!trimmedMessageId) return null;
    const state = get();
    const existing = state.entries[scope.scopeKey];
    if (
      existing &&
      entryMatchesBotConversationScope(
        existing,
        state.authEpoch,
        scope.host,
        scope.account,
        scope.botId,
        scope.conversationId,
      ) &&
      existing.state === "pending"
    ) {
      return null;
    }
    const token = nextSendToken++;
    const nextEntry: BotConversationSendEntry = {
      token,
      authEpoch: state.authEpoch,
      host: scope.host,
      account: scope.account,
      botId: scope.botId,
      conversationId: scope.conversationId,
      clientMessageId: trimmedMessageId,
      signature,
      state: "pending",
      error: null,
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
      clientMessageId: nextEntry.clientMessageId,
    };
  },
  completeSend: (handle) => {
    if (useConnectionStore.getState().auth === "unauthorized") return false;
    const state = get();
    if (handle.authEpoch !== state.authEpoch) return false;
    const key = rekeyTracker.resolve(handle.scopeKey);
    const existing = state.entries[key];
    if (!existing) return false;
    if (
      existing.token !== handle.token ||
      existing.authEpoch !== state.authEpoch ||
      existing.botId !== handle.botId
    ) {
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
  failSend: (handle, error) => {
    if (useConnectionStore.getState().auth === "unauthorized") return false;
    const state = get();
    if (handle.authEpoch !== state.authEpoch) return false;
    const key = rekeyTracker.resolve(handle.scopeKey);
    const existing = state.entries[key];
    if (!existing) return false;
    if (
      existing.token !== handle.token ||
      existing.authEpoch !== state.authEpoch ||
      existing.botId !== handle.botId
    ) {
      return false;
    }
    const normalizedError = error?.trim() || null;
    set((prev) => {
      const current = prev.entries[key];
      if (!current || current.token !== handle.token || current.authEpoch !== prev.authEpoch) {
        return prev;
      }
      return {
        entries: {
          ...prev.entries,
          [key]: {
            ...current,
            state: "failed",
            error: normalizedError,
          },
        },
      };
    });
    return true;
  },
  resolveRetryClientMessageId: (botId, conversationId, signature) => {
    const entry = get().getEntry(botId, conversationId);
    if (entry?.state !== "failed") return null;
    return entry.signature === signature ? entry.clientMessageId : null;
  },
  isLocked: (botId, conversationId) => {
    const entry = get().getEntry(botId, conversationId);
    return entry?.state === "pending";
  },
  hasPendingSendForBot: (botId) => {
    const trimmedBotId = botId.trim();
    if (!trimmedBotId) return false;
    const conn = useConnectionStore.getState();
    if (conn.auth === "unauthorized") return false;
    const host = resolveBotConversationHost(conn.hostInstanceId);
    const account = resolveBotConversationAccount(conn.accountScope);
    const state = get();
    for (const entry of Object.values(state.entries)) {
      if (
        entry.state === "pending" &&
        entry.authEpoch === state.authEpoch &&
        entry.host === host &&
        entry.account === account &&
        entry.botId === trimmedBotId
      ) {
        return true;
      }
    }
    return false;
  },
  getError: (botId, conversationId) => {
    const entry = get().getEntry(botId, conversationId);
    return entry?.state === "failed" ? entry.error : null;
  },
  getEntry: (botId, conversationId) => {
    const scope = resolveSendScope(botId, conversationId);
    if (!scope) return null;
    const state = get();
    const entry = state.entries[scope.scopeKey];
    if (
      !entry ||
      !entryMatchesBotConversationScope(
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
  rekeyDefaultConversation: (botId, toConversationId) => {
    const trimmedTo = toConversationId.trim();
    if (!trimmedTo) return;
    const scope = resolveSendScope(botId, "");
    if (!scope) return;
    const state = get();
    const entry = state.entries[scope.scopeKey];
    if (
      !entry ||
      !entryMatchesBotConversationScope(
        entry,
        state.authEpoch,
        scope.host,
        scope.account,
        scope.botId,
        "",
      )
    ) {
      return;
    }
    const nextKey = buildBotConversationScopeKey(scope.host, scope.account, scope.botId, trimmedTo);
    if (nextKey in state.entries) return;
    const next = { ...state.entries };
    delete next[scope.scopeKey];
    next[nextKey] = { ...entry, conversationId: trimmedTo };
    rekeyTracker.record(scope.scopeKey, nextKey);
    set({ entries: next });
  },
  rekeyHostSegment: (fromHost, toHost) => {
    if (fromHost === toHost) return;
    const current = get().entries;
    const next: Record<string, BotConversationSendEntry> = {};
    let changed = false;
    for (const [key, entry] of Object.entries(current)) {
      if (entry.host !== fromHost) {
        next[key] = entry;
        continue;
      }
      const nextKey = buildBotConversationScopeKey(
        toHost,
        entry.account,
        entry.botId,
        entry.conversationId,
      );
      if (!(nextKey in next)) {
        next[nextKey] = { ...entry, host: toHost };
      }
      rekeyTracker.record(key, nextKey);
      changed = true;
    }
    if (changed) {
      set({ entries: next });
    }
  },
  purgeAll: () => {
    rekeyTracker.clear();
    set((prev) => ({
      authEpoch: prev.authEpoch + 1,
      entries: {},
    }));
  },
}));

export function useBotConversationSendLocked(
  botId: string | null,
  conversationId: string | null | undefined,
): boolean {
  const auth = useConnectionStore((s) => s.auth);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  return useBotConversationSendStore((state) => {
    if (auth === "unauthorized" || !botId) return false;
    const trimmedBotId = botId.trim();
    if (!trimmedBotId) return false;
    const normalizedConv = normalizeSendConversationId(conversationId);
    const host = resolveBotConversationHost(hostInstanceId);
    const account = resolveBotConversationAccount(accountScope);
    const key = buildBotConversationScopeKey(host, account, trimmedBotId, normalizedConv);
    const entry = state.entries[key];
    if (
      !entry ||
      !entryMatchesBotConversationScope(
        entry,
        state.authEpoch,
        host,
        account,
        trimmedBotId,
        normalizedConv,
      )
    ) {
      return false;
    }
    return entry.state === "pending";
  });
}

export function useBotConversationSendError(
  botId: string | null,
  conversationId: string | null | undefined,
): string | null {
  const auth = useConnectionStore((s) => s.auth);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  return useBotConversationSendStore((state) => {
    if (auth === "unauthorized" || !botId) return null;
    const trimmedBotId = botId.trim();
    if (!trimmedBotId) return null;
    const normalizedConv = normalizeSendConversationId(conversationId);
    const host = resolveBotConversationHost(hostInstanceId);
    const account = resolveBotConversationAccount(accountScope);
    const key = buildBotConversationScopeKey(host, account, trimmedBotId, normalizedConv);
    const entry = state.entries[key];
    if (
      !entry ||
      !entryMatchesBotConversationScope(
        entry,
        state.authEpoch,
        host,
        account,
        trimmedBotId,
        normalizedConv,
      )
    ) {
      return null;
    }
    return entry.state === "failed" ? entry.error : null;
  });
}

subscribeBotConversationAuthAndScope({
  purgeAll: () => useBotConversationSendStore.getState().purgeAll(),
  rekeyHostSegment: (fromHost, toHost) =>
    useBotConversationSendStore.getState().rekeyHostSegment(fromHost, toHost),
  purgeOnNullDraftScope: false,
});
