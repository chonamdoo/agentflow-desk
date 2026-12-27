import { create } from "zustand";
import { isRememberedTerminal, isSameBotTurnMessageId } from "@/components/bots/bot-chat-progress";
import { isBotChatRowTerminal } from "@/components/bots/bot-chat-state";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { subscribeBotConversationAuthAndScope } from "./bot-conversation-scope";
import { useConnectionStore } from "./connection";

interface StopEntryBase {
  readonly token: number;
  readonly botId: string;
  readonly conversationId: string;
}

export type BotConversationStopEntry =
  | (StopEntryBase & {
      readonly kind: "intent";
      readonly sendToken: number;
      readonly send: (conversationId: string) => Promise<boolean>;
    })
  | (StopEntryBase & { readonly kind: "sent"; readonly messageId: string });

let nextStopToken = 1;
let nextSendToken = 1;
const openSendByBot = new Map<string, number>();

function scopeKeyOf(botId: string, conversationId: string): string {
  return `${botId.trim()}\0${conversationId.trim()}`;
}

function isEntryLockedForTurn(
  entry: BotConversationStopEntry | undefined,
  activeMessageId: string | null,
): boolean {
  if (!entry) return false;
  if (entry.kind === "intent") return true;
  const active = activeMessageId?.trim() ?? "";
  return Boolean(active && isSameBotTurnMessageId(entry.messageId, active));
}

function isStoppableAnswer(answer: BotChatMessageRow): boolean {
  return (
    !isBotChatRowTerminal(answer) &&
    !isRememberedTerminal(answer.botId, answer.conversationId, answer.messageId)
  );
}

interface BotConversationStopStoreState {
  authEpoch: number;
  entries: Readonly<Record<string, BotConversationStopEntry>>;
  requestStop: (
    botId: string,
    conversationId: string,
    messageId: string | null,
    send: (conversationId: string) => Promise<boolean>,
  ) => boolean;
  beginSend: (botId: string) => number;
  endSend: (sendToken: number, answer: BotChatMessageRow | null) => void;
  recordTerminal: (botId: string, conversationId: string, messageId: string) => void;
  reconcileTranscript: (
    botId: string,
    conversationId: string,
    rows: readonly BotChatMessageRow[],
  ) => void;
  purgeAll: () => void;
}

export const useBotConversationStopStore = create<BotConversationStopStoreState>()((set, get) => {
  const removeEntry = (key: string, token: number) => {
    set((prev) => {
      const current = prev.entries[key];
      if (!current || current.token !== token) return prev;
      const next = { ...prev.entries };
      delete next[key];
      return { entries: next };
    });
  };

  const putEntry = (key: string, entry: BotConversationStopEntry) => {
    set((prev) => ({ entries: { ...prev.entries, [key]: entry } }));
  };

  const dispatchStop = (
    key: string,
    token: number,
    send: (conversationId: string) => Promise<boolean>,
    conversationId: string,
  ) => {
    void send(conversationId).then(
      (ok) => {
        if (!ok) removeEntry(key, token);
      },
      () => {
        removeEntry(key, token);
      },
    );
  };

  return {
    authEpoch: 1,
    entries: {},
    requestStop: (botId, conversationId, messageId, send) => {
      if (useConnectionStore.getState().auth === "unauthorized") return false;
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId.trim();
      const trimmedMsgId = messageId?.trim() || null;
      if (!trimmedBotId || (!trimmedConvId && trimmedMsgId)) return false;
      const key = scopeKeyOf(trimmedBotId, trimmedConvId);
      if (isEntryLockedForTurn(get().entries[key], trimmedMsgId)) return false;
      const base = {
        token: nextStopToken++,
        botId: trimmedBotId,
        conversationId: trimmedConvId,
      };
      if (trimmedMsgId) {
        putEntry(key, { ...base, kind: "sent", messageId: trimmedMsgId });
        dispatchStop(key, base.token, send, trimmedConvId);
        return true;
      }
      const sendToken = openSendByBot.get(trimmedBotId);
      if (sendToken === undefined) return false;
      putEntry(key, { ...base, kind: "intent", sendToken, send });
      return true;
    },
    beginSend: (botId) => {
      const sendToken = nextSendToken++;
      openSendByBot.set(botId.trim(), sendToken);
      return sendToken;
    },
    endSend: (sendToken, answer) => {
      for (const [botId, openToken] of openSendByBot) {
        if (openToken === sendToken) openSendByBot.delete(botId);
      }
      for (const [key, entry] of Object.entries(get().entries)) {
        if (entry.kind !== "intent" || entry.sendToken !== sendToken) continue;
        removeEntry(key, entry.token);
        if (
          answer &&
          answer.botId === entry.botId &&
          (!entry.conversationId || answer.conversationId === entry.conversationId) &&
          isStoppableAnswer(answer)
        ) {
          const { botId, send } = entry;
          const { conversationId, messageId } = answer;
          const token = nextStopToken++;
          const sentKey = scopeKeyOf(botId, conversationId);
          putEntry(sentKey, { token, botId, conversationId, kind: "sent", messageId });
          dispatchStop(sentKey, token, send, conversationId);
        }
      }
    },
    recordTerminal: (botId, conversationId, messageId) => {
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId.trim();
      const trimmedMsgId = messageId.trim();
      if (!trimmedBotId || !trimmedMsgId || useConnectionStore.getState().auth === "unauthorized") {
        return;
      }
      for (const [key, entry] of Object.entries(get().entries)) {
        if (entry.kind !== "sent" || entry.botId !== trimmedBotId) continue;
        if (trimmedConvId && entry.conversationId !== trimmedConvId) continue;
        if (isSameBotTurnMessageId(entry.messageId, trimmedMsgId)) {
          removeEntry(key, entry.token);
        }
      }
    },
    reconcileTranscript: (botId, conversationId, rows) => {
      if (rows.length === 0 || useConnectionStore.getState().auth === "unauthorized") return;
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId.trim();
      if (!trimmedBotId || !trimmedConvId) return;
      const key = scopeKeyOf(trimmedBotId, trimmedConvId);
      const entry = get().entries[key];
      if (entry?.kind !== "sent") return;
      const finished = rows.some(
        (row) =>
          row.role === "assistant" &&
          row.botId === trimmedBotId &&
          row.conversationId === trimmedConvId &&
          isSameBotTurnMessageId(entry.messageId, row.messageId) &&
          isBotChatRowTerminal(row),
      );
      if (finished) removeEntry(key, entry.token);
    },
    purgeAll: () => {
      set((prev) => ({ authEpoch: prev.authEpoch + 1, entries: {} }));
    },
  };
});

export function useBotConversationStopLocked(
  botId: string | null,
  conversationId: string | null,
  activeMessageId: string | null,
): boolean {
  const auth = useConnectionStore((s) => s.auth);
  return useBotConversationStopStore((state) => {
    if (auth === "unauthorized" || !botId?.trim()) return false;
    if (state.entries[scopeKeyOf(botId, "")]) return true;
    if (!conversationId?.trim()) return false;
    return isEntryLockedForTurn(state.entries[scopeKeyOf(botId, conversationId)], activeMessageId);
  });
}

subscribeBotConversationAuthAndScope({
  purgeAll: () => useBotConversationStopStore.getState().purgeAll(),
});
