import { create } from "zustand";
import { subscribeBotConversationAuthAndScope } from "./bot-conversation-scope";
import { useConnectionStore } from "./connection";

interface SendEntry {
  readonly token: number;
  readonly authEpoch: number;
  readonly botId: string;
  readonly conversationId: string;
  readonly clientMessageId: string;
  readonly signature: string;
  readonly state: "pending" | "failed";
  readonly error: string | null;
}

interface SendHandle {
  readonly token: number;
  readonly authEpoch: number;
}

let nextSendToken = 1;

function scopeKeyOf(botId: string, conversationId: string | null | undefined): string {
  return `${botId.trim()}\0${conversationId?.trim() ?? ""}`;
}

function findEntryByToken(
  entries: Readonly<Record<string, SendEntry>>,
  token: number,
): readonly [string, SendEntry] | null {
  for (const pair of Object.entries(entries)) {
    if (pair[1].token === token) return pair;
  }
  return null;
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
  const { botId, conversationId, text, attachments, material, modelSelection } = input;
  return JSON.stringify([
    botId.trim(),
    conversationId?.trim() ?? "",
    text,
    attachments?.map((a) => [a.type, a.name, a.mediaType ?? "", a.path ?? "", a.data ?? ""]) ??
      null,
    material ? [material.projectId, material.id, material.kind, material.sha256] : null,
    modelSelection
      ? [modelSelection.provider, modelSelection.accountId, modelSelection.model]
      : null,
  ]);
}

interface BotConversationSendStoreState {
  authEpoch: number;
  entries: Readonly<Record<string, SendEntry>>;
  beginSend: (
    botId: string,
    conversationId: string | null | undefined,
    clientMessageId: string,
    signature: string,
  ) => SendHandle | null;
  completeSend: (handle: SendHandle) => boolean;
  failSend: (handle: SendHandle, error: string | null) => boolean;
  resolveRetryClientMessageId: (
    botId: string,
    conversationId: string | null | undefined,
    signature: string,
  ) => string | null;
  isLocked: (botId: string, conversationId: string | null | undefined) => boolean;
  hasPendingSendForBot: (botId: string) => boolean;
  getEntry: (botId: string, conversationId: string | null | undefined) => SendEntry | null;
  rekeyDefaultConversation: (botId: string, toConversationId: string) => void;
  purgeAll: () => void;
}

export const useBotConversationSendStore = create<BotConversationSendStoreState>()((set, get) => {
  const removeEntry = (handle: SendHandle): boolean => {
    if (useConnectionStore.getState().auth === "unauthorized") return false;
    const state = get();
    if (handle.authEpoch !== state.authEpoch) return false;
    const found = findEntryByToken(state.entries, handle.token);
    if (!found) return false;
    const [key] = found;
    set((prev) => {
      if (prev.authEpoch !== handle.authEpoch || prev.entries[key]?.token !== handle.token) {
        return prev;
      }
      const next = { ...prev.entries };
      delete next[key];
      return { entries: next };
    });
    return true;
  };

  return {
    authEpoch: 1,
    entries: {},
    beginSend: (botId, conversationId, clientMessageId, signature) => {
      if (useConnectionStore.getState().auth === "unauthorized") return null;
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId?.trim() ?? "";
      const trimmedMessageId = clientMessageId.trim();
      if (!trimmedBotId || !trimmedMessageId) return null;
      const key = scopeKeyOf(trimmedBotId, trimmedConvId);
      const state = get();
      if (state.entries[key]?.state === "pending") return null;
      const token = nextSendToken++;
      const entry: SendEntry = {
        token,
        authEpoch: state.authEpoch,
        botId: trimmedBotId,
        conversationId: trimmedConvId,
        clientMessageId: trimmedMessageId,
        signature,
        state: "pending",
        error: null,
      };
      set((prev) => ({ entries: { ...prev.entries, [key]: entry } }));
      return { token, authEpoch: entry.authEpoch };
    },
    completeSend: (handle) => removeEntry(handle),
    failSend: (handle, error) => {
      if (useConnectionStore.getState().auth === "unauthorized") return false;
      const state = get();
      if (handle.authEpoch !== state.authEpoch) return false;
      const found = findEntryByToken(state.entries, handle.token);
      if (!found) return false;
      const [key] = found;
      const normalizedError = error?.trim() || null;
      set((prev) => {
        const current = prev.entries[key];
        if (prev.authEpoch !== handle.authEpoch || current?.token !== handle.token) return prev;
        return {
          entries: {
            ...prev.entries,
            [key]: { ...current, state: "failed", error: normalizedError },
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
    isLocked: (botId, conversationId) => get().getEntry(botId, conversationId)?.state === "pending",
    hasPendingSendForBot: (botId) => {
      const trimmedBotId = botId.trim();
      if (!trimmedBotId || useConnectionStore.getState().auth === "unauthorized") return false;
      return Object.values(get().entries).some(
        (entry) => entry.state === "pending" && entry.botId === trimmedBotId,
      );
    },
    getEntry: (botId, conversationId) => {
      if (useConnectionStore.getState().auth === "unauthorized" || !botId.trim()) return null;
      return get().entries[scopeKeyOf(botId, conversationId)] ?? null;
    },
    rekeyDefaultConversation: (botId, toConversationId) => {
      const trimmedBotId = botId.trim();
      const trimmedTo = toConversationId.trim();
      if (!trimmedBotId || !trimmedTo || useConnectionStore.getState().auth === "unauthorized") {
        return;
      }
      const fromKey = scopeKeyOf(trimmedBotId, "");
      const toKey = scopeKeyOf(trimmedBotId, trimmedTo);
      const state = get();
      const entry = state.entries[fromKey];
      if (!entry || toKey in state.entries) return;
      const next = { ...state.entries };
      delete next[fromKey];
      next[toKey] = { ...entry, conversationId: trimmedTo };
      set({ entries: next });
    },
    purgeAll: () => set((prev) => ({ authEpoch: prev.authEpoch + 1, entries: {} })),
  };
});

export function useBotConversationSendLocked(
  botId: string | null,
  conversationId: string | null | undefined,
): boolean {
  const auth = useConnectionStore((s) => s.auth);
  return useBotConversationSendStore((state) => {
    if (auth === "unauthorized" || !botId?.trim()) return false;
    return state.entries[scopeKeyOf(botId, conversationId)]?.state === "pending";
  });
}

export function useBotConversationSendError(
  botId: string | null,
  conversationId: string | null | undefined,
): string | null {
  const auth = useConnectionStore((s) => s.auth);
  return useBotConversationSendStore((state) => {
    if (auth === "unauthorized" || !botId?.trim()) return null;
    const entry = state.entries[scopeKeyOf(botId, conversationId)];
    return entry?.state === "failed" ? entry.error : null;
  });
}

subscribeBotConversationAuthAndScope({
  purgeAll: () => useBotConversationSendStore.getState().purgeAll(),
});
