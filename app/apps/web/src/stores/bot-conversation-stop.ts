import { create } from "zustand";
import { isSameBotTurnMessageId } from "@/components/bots/bot-chat-progress";
import { compareBotChatMessages, isBotChatRowTerminal } from "@/components/bots/bot-chat-state";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { subscribeBotConversationAuthAndScope } from "./bot-conversation-scope";
import { useConnectionStore } from "./connection";

export interface BotConversationStopEntry {
  readonly token: number;
  readonly botId: string;
  readonly conversationId: string;
  readonly messageId: string | null;
  readonly baselineMessageId: string | null;
  readonly kind: "intent" | "sent";
  readonly send: () => Promise<boolean>;
}

let nextStopToken = 1;

function scopeKeyOf(botId: string, conversationId: string): string {
  return `${botId.trim()}\0${conversationId.trim()}`;
}

function isEntryLockedForTurn(
  entry: BotConversationStopEntry | undefined,
  activeMessageId: string | null,
): boolean {
  if (!entry) return false;
  if (entry.kind === "intent" || !entry.messageId) return true;
  const active = activeMessageId?.trim() ?? "";
  return Boolean(active && isSameBotTurnMessageId(entry.messageId, active));
}

function isBaselineTurn(entry: BotConversationStopEntry, messageId: string): boolean {
  return Boolean(
    entry.baselineMessageId && isSameBotTurnMessageId(entry.baselineMessageId, messageId),
  );
}

interface BotConversationStopStoreState {
  authEpoch: number;
  entries: Readonly<Record<string, BotConversationStopEntry>>;
  requestStop: (
    botId: string,
    conversationId: string,
    messageId: string | null,
    baselineMessageId: string | null,
    send: () => Promise<boolean>,
  ) => boolean;
  observeActiveTurn: (botId: string, conversationId: string, messageId: string) => void;
  dropIntent: (botId: string, conversationId?: string | null) => void;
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

  const dispatchStop = (key: string, token: number, send: () => Promise<boolean>) => {
    void send().then(
      (ok) => {
        if (!ok) removeEntry(key, token);
      },
      () => {
        removeEntry(key, token);
      },
    );
  };

  const bindAndDispatch = (key: string, entry: BotConversationStopEntry, messageId: string) => {
    const token = nextStopToken++;
    set((prev) => {
      const current = prev.entries[key];
      if (!current || current.token !== entry.token || current.kind !== "intent") return prev;
      return {
        entries: {
          ...prev.entries,
          [key]: { ...current, token, kind: "sent", messageId, baselineMessageId: null },
        },
      };
    });
    const updated = get().entries[key];
    if (updated && updated.token === token) {
      dispatchStop(key, token, updated.send);
    }
  };

  return {
    authEpoch: 1,
    entries: {},
    requestStop: (botId, conversationId, messageId, baselineMessageId, send) => {
      if (useConnectionStore.getState().auth === "unauthorized") return false;
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId.trim();
      if (!trimmedBotId || !trimmedConvId) return false;
      const key = scopeKeyOf(trimmedBotId, trimmedConvId);
      const trimmedMsgId = messageId?.trim() || null;
      if (isEntryLockedForTurn(get().entries[key], trimmedMsgId)) return false;
      const token = nextStopToken++;
      const entry: BotConversationStopEntry = {
        token,
        botId: trimmedBotId,
        conversationId: trimmedConvId,
        messageId: trimmedMsgId,
        baselineMessageId: trimmedMsgId ? null : baselineMessageId?.trim() || null,
        kind: trimmedMsgId ? "sent" : "intent",
        send,
      };
      set((prev) => ({ entries: { ...prev.entries, [key]: entry } }));
      if (trimmedMsgId) {
        dispatchStop(key, token, send);
      }
      return true;
    },
    observeActiveTurn: (botId, conversationId, messageId) => {
      const trimmedMsgId = messageId.trim();
      if (!trimmedMsgId || useConnectionStore.getState().auth === "unauthorized") return;
      const key = scopeKeyOf(botId, conversationId);
      const entry = get().entries[key];
      if (!entry) return;
      if (entry.kind === "intent" || !entry.messageId) {
        if (!isBaselineTurn(entry, trimmedMsgId)) {
          bindAndDispatch(key, entry, trimmedMsgId);
        }
        return;
      }
      if (!isSameBotTurnMessageId(entry.messageId, trimmedMsgId)) {
        removeEntry(key, entry.token);
      }
    },
    dropIntent: (botId, conversationId = null) => {
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId?.trim() ?? "";
      if (!trimmedBotId) return;
      set((prev) => {
        const next = { ...prev.entries };
        let changed = false;
        for (const [key, entry] of Object.entries(prev.entries)) {
          if (entry.kind !== "intent" || entry.botId !== trimmedBotId) continue;
          if (trimmedConvId && entry.conversationId !== trimmedConvId) continue;
          delete next[key];
          changed = true;
        }
        return changed ? { entries: next } : prev;
      });
    },
    recordTerminal: (botId, conversationId, messageId) => {
      const trimmedBotId = botId.trim();
      const trimmedConvId = conversationId.trim();
      const trimmedMsgId = messageId.trim();
      if (!trimmedBotId || !trimmedMsgId || useConnectionStore.getState().auth === "unauthorized") {
        return;
      }
      for (const [key, entry] of Object.entries(get().entries)) {
        if (entry.botId !== trimmedBotId) continue;
        if (trimmedConvId && entry.conversationId !== trimmedConvId) continue;
        if (entry.messageId) {
          if (isSameBotTurnMessageId(entry.messageId, trimmedMsgId)) {
            removeEntry(key, entry.token);
          }
        } else if (trimmedConvId && !isBaselineTurn(entry, trimmedMsgId)) {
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
      if (!entry) return;
      const assistantRows = rows
        .filter(
          (row) =>
            row.role === "assistant" &&
            row.botId === trimmedBotId &&
            row.conversationId === trimmedConvId,
        )
        .sort(compareBotChatMessages);
      if (assistantRows.length === 0) return;
      if (entry.kind === "intent" || !entry.messageId) {
        const latest = assistantRows.at(-1);
        if (!latest || isBaselineTurn(entry, latest.messageId)) return;
        if (isBotChatRowTerminal(latest)) {
          removeEntry(key, entry.token);
        } else {
          bindAndDispatch(key, entry, latest.messageId);
        }
        return;
      }
      const targetId = entry.messageId;
      let lastMatchedIndex = -1;
      for (let i = 0; i < assistantRows.length; i += 1) {
        const row = assistantRows[i];
        if (!row || !isSameBotTurnMessageId(targetId, row.messageId)) continue;
        if (isBotChatRowTerminal(row)) {
          removeEntry(key, entry.token);
          return;
        }
        lastMatchedIndex = i;
      }
      if (lastMatchedIndex >= 0) {
        const hasNewerTurn = assistantRows
          .slice(lastMatchedIndex + 1)
          .some((row) => !isSameBotTurnMessageId(targetId, row.messageId));
        if (hasNewerTurn) removeEntry(key, entry.token);
        return;
      }
      const hasOtherActiveTurn = assistantRows.some(
        (row) => !isSameBotTurnMessageId(targetId, row.messageId) && !isBotChatRowTerminal(row),
      );
      if (hasOtherActiveTurn) removeEntry(key, entry.token);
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
    if (auth === "unauthorized" || !botId?.trim() || !conversationId?.trim()) return false;
    return isEntryLockedForTurn(state.entries[scopeKeyOf(botId, conversationId)], activeMessageId);
  });
}

subscribeBotConversationAuthAndScope({
  purgeAll: () => useBotConversationStopStore.getState().purgeAll(),
});
