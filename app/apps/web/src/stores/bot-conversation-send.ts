import { create } from "zustand";
import { subscribeBotConversationAuthAndScope } from "./bot-conversation-scope";
import { useConnectionStore } from "./connection";

interface PendingSend {
  readonly token: number;
  readonly botId: string;
  readonly clientMessageId: string;
}

interface BotConversationSendStoreState {
  pending: readonly PendingSend[];
  beginSend: (botId: string, clientMessageId: string) => number | null;
  endSend: (token: number) => void;
  purgeAll: () => void;
}

let nextSendToken = 1;

export const useBotConversationSendStore = create<BotConversationSendStoreState>()((set, get) => ({
  pending: [],
  beginSend: (botId, clientMessageId) => {
    if (
      useConnectionStore.getState().auth === "unauthorized" ||
      get().pending.some((send) => send.botId === botId)
    ) {
      return null;
    }
    const token = nextSendToken++;
    set(({ pending }) => ({ pending: [...pending, { token, botId, clientMessageId }] }));
    return token;
  },
  endSend: (token) =>
    set(({ pending }) => ({ pending: pending.filter((send) => send.token !== token) })),
  purgeAll: () => set({ pending: [] }),
}));

export function useBotSendPending(botId: string | null): boolean {
  return useBotConversationSendStore((state) => state.pending.some((send) => send.botId === botId));
}

subscribeBotConversationAuthAndScope({
  purgeAll: () => useBotConversationSendStore.getState().purgeAll(),
});
