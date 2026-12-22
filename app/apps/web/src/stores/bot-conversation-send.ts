import { create } from "zustand";
import { subscribeBotConversationAuthAndScope } from "./bot-conversation-scope";
import { useConnectionStore } from "./connection";

interface SendEntry {
  readonly token: number;
  readonly botId: string;
  readonly conversationId: string;
  readonly clientMessageId: string;
  readonly state: "pending" | "failed";
  readonly error: string | null;
}

interface BotConversationSendStoreState {
  entries: readonly SendEntry[];
  beginSend: (
    botId: string,
    conversationId: string | null | undefined,
    clientMessageId: string,
  ) => number | null;
  completeSend: (token: number) => void;
  failSend: (token: number, error: string | null) => boolean;
  hasPendingSendForBot: (botId: string | null) => boolean;
  getEntry: (botId: string | null, conversationId: string | null | undefined) => SendEntry | null;
  purgeAll: () => void;
}

let nextSendToken = 1;

function isInConversation(entry: SendEntry, botId: string, conversationId: string): boolean {
  return (
    entry.botId === botId &&
    (!entry.conversationId || !conversationId || entry.conversationId === conversationId)
  );
}

export const useBotConversationSendStore = create<BotConversationSendStoreState>()((set, get) => ({
  entries: [],
  beginSend: (botId, conversationId, clientMessageId) => {
    if (useConnectionStore.getState().auth === "unauthorized" || get().hasPendingSendForBot(botId))
      return null;
    const conversation = conversationId ?? "";
    const token = nextSendToken++;
    set(({ entries }) => ({
      entries: [
        ...entries.filter((entry) => !isInConversation(entry, botId, conversation)),
        {
          token,
          botId,
          conversationId: conversation,
          clientMessageId,
          state: "pending",
          error: null,
        },
      ],
    }));
    return token;
  },
  completeSend: (token) =>
    set(({ entries }) => ({ entries: entries.filter((entry) => entry.token !== token) })),
  failSend: (token, error) => {
    if (!get().entries.some((entry) => entry.token === token)) return false;
    set(({ entries }) => ({
      entries: entries.map((entry) =>
        entry.token === token ? { ...entry, state: "failed", error } : entry,
      ),
    }));
    return true;
  },
  hasPendingSendForBot: (botId) =>
    get().entries.some((entry) => entry.botId === botId && entry.state === "pending"),
  getEntry: (botId, conversationId) =>
    get().entries.findLast((entry) => isInConversation(entry, botId ?? "", conversationId ?? "")) ??
    null,
  purgeAll: () => set({ entries: [] }),
}));

export function useBotSendPending(botId: string | null): boolean {
  return useBotConversationSendStore((state) => state.hasPendingSendForBot(botId));
}

export function useBotConversationSendError(
  botId: string | null,
  conversationId: string | null,
): string | null {
  return useBotConversationSendStore(
    (state) => state.getEntry(botId, conversationId)?.error ?? null,
  );
}

subscribeBotConversationAuthAndScope({
  purgeAll: () => useBotConversationSendStore.getState().purgeAll(),
});
