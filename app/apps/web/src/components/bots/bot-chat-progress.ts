import {
  type BotChatProgressEvent,
  BotChatProgressEvent as BotChatProgressEventSchema,
  type BotChatProgressPayload,
} from "@codeden/contracts";
import { useSyncExternalStore } from "react";
import {
  isBotChatRowTerminal,
  resolveBotChatPhaseMeta,
  resolveBotMessagePhase,
} from "./bot-chat-state";
import type { BotChatMessageRow } from "./bots-api";

export type { BotChatProgressEvent, BotChatProgressPayload };

export interface BotChatProgressSnapshot {
  readonly botId: string;
  readonly conversationId: string;
  readonly messageId: string;
  readonly phase: string;
  readonly label: string;
  readonly heartbeat: boolean;
  readonly hasOutput: boolean;
  readonly startedAt: number;
  readonly updatedAt: number;
}

interface TerminalEntry {
  readonly botId: string;
  readonly conversationId: string;
  readonly messageId: string;
}

const MAX_TERMINAL_IDS = 256;
const activeByScope = new Map<string, BotChatProgressSnapshot>();
const terminalEntries: TerminalEntry[] = [];
const storeListeners = new Set<() => void>();

function scopeKey(botId: string, conversationId: string): string {
  return `${botId}\0${conversationId.trim()}`;
}

function conversationsMatch(a: string, b: string): boolean {
  const left = a.trim();
  const right = b.trim();
  return !left || !right || left === right;
}

export function isSameBotTurnMessageId(a: string, b: string): boolean {
  const left = a.trim();
  const right = b.trim();
  if (!left || !right) return false;
  return left === right || left.startsWith(`${right}:`) || right.startsWith(`${left}:`);
}

function emitChange(): void {
  for (const listener of storeListeners) listener();
}

function parseEventEpoch(ts: string): number {
  const parsed = Date.parse(ts);
  return Number.isFinite(parsed) ? parsed : Date.now();
}

export function isRememberedTerminal(
  botId: string,
  conversationId: string,
  messageId: string,
): boolean {
  return terminalEntries.some(
    (entry) =>
      entry.botId === botId &&
      conversationsMatch(entry.conversationId, conversationId) &&
      isSameBotTurnMessageId(entry.messageId, messageId),
  );
}

function rememberTerminal(botId: string, conversationId: string, messageId: string): void {
  const trimmedBotId = botId.trim();
  const trimmedMessageId = messageId.trim();
  const trimmedConversationId = conversationId.trim();
  if (!trimmedBotId || !trimmedMessageId) return;
  const duplicateIndex = terminalEntries.findIndex(
    (entry) =>
      entry.botId === trimmedBotId &&
      entry.conversationId === trimmedConversationId &&
      entry.messageId === trimmedMessageId,
  );
  if (duplicateIndex >= 0) {
    terminalEntries.splice(duplicateIndex, 1);
  }
  terminalEntries.push({
    botId: trimmedBotId,
    conversationId: trimmedConversationId,
    messageId: trimmedMessageId,
  });
  while (terminalEntries.length > MAX_TERMINAL_IDS) {
    terminalEntries.shift();
  }
}

export function formatBotProgressStageLabel(phase: string): string {
  switch (phase) {
    case "waiting_workspace":
      return "작업 폴더 대기 중…";
    case "pending":
      return "대기 · 진행 중";
    case "pass1":
      return "1단계 진행 중";
    case "pass2":
      return "2단계 진행 중";
    case "synthesis":
      return "결과 종합 진행 중";
    default:
      return "응답 생성 진행 중";
  }
}

export function recordBotChatProgress(event: BotChatProgressEvent): void {
  const parsed = BotChatProgressEventSchema.safeParse(event);
  if (!parsed.success) return;
  const p = parsed.data.payload;
  const conversationId = p.conversationId.trim();
  if (isRememberedTerminal(p.botId, conversationId, p.messageId)) return;
  const eventAt = parseEventEpoch(parsed.data.ts);
  const key = scopeKey(p.botId, conversationId);
  const existing = activeByScope.get(key);
  const sameTurn = existing ? isSameBotTurnMessageId(existing.messageId, p.messageId) : false;
  const startedAt = sameTurn && existing ? existing.startedAt : eventAt;
  const next: BotChatProgressSnapshot = {
    botId: p.botId,
    conversationId,
    messageId: p.messageId,
    phase: p.phase || "working",
    label: p.label.trim() || formatBotProgressStageLabel(p.phase),
    heartbeat: p.heartbeat,
    hasOutput: p.hasOutput,
    startedAt,
    updatedAt: Math.max(startedAt, eventAt),
  };
  activeByScope.set(key, next);
  emitChange();
}

export function recordBotChatTerminal(botId: string, messageId: string, conversationId = ""): void {
  const trimmedBotId = botId.trim();
  const trimmedMessageId = messageId.trim();
  if (!trimmedBotId || !trimmedMessageId) return;
  const trimmedConversationId = conversationId.trim();
  rememberTerminal(trimmedBotId, trimmedConversationId, trimmedMessageId);
  let removed = false;
  for (const [key, entry] of activeByScope.entries()) {
    if (
      entry.botId === trimmedBotId &&
      conversationsMatch(entry.conversationId, trimmedConversationId) &&
      isSameBotTurnMessageId(entry.messageId, trimmedMessageId)
    ) {
      activeByScope.delete(key);
      removed = true;
    }
  }
  if (removed) {
    emitChange();
  }
}

export function resetBotChatProgressStore(): void {
  const hadEntries = activeByScope.size > 0 || terminalEntries.length > 0;
  activeByScope.clear();
  terminalEntries.length = 0;
  if (hadEntries) {
    emitChange();
  }
}

function selectActiveProgressSnapshot(
  botId: string | null,
  conversationId: string | null,
): BotChatProgressSnapshot | null {
  if (!botId) return null;
  const trimmedConversationId = conversationId?.trim() ?? "";
  if (trimmedConversationId) {
    return activeByScope.get(scopeKey(botId, trimmedConversationId)) ?? null;
  }
  let latest: BotChatProgressSnapshot | null = null;
  for (const entry of activeByScope.values()) {
    if (entry.botId !== botId) continue;
    if (!latest || entry.updatedAt >= latest.updatedAt) {
      latest = entry;
    }
  }
  return latest;
}

export function resolveActiveBotChatProgress(
  botId: string | null,
  conversationId: string | null,
  messages: readonly BotChatMessageRow[],
  liveSnapshot: BotChatProgressSnapshot | null,
): BotChatProgressSnapshot | null {
  if (!botId) return null;
  const targetConversationId = conversationId?.trim() ?? "";
  if (liveSnapshot && liveSnapshot.botId === botId) {
    const scopeMatches =
      !targetConversationId ||
      !liveSnapshot.conversationId ||
      liveSnapshot.conversationId === targetConversationId;
    if (scopeMatches) {
      const matched = messages.find(
        (row) =>
          row.botId === botId &&
          conversationsMatch(row.conversationId, liveSnapshot.conversationId) &&
          isSameBotTurnMessageId(liveSnapshot.messageId, row.messageId),
      );
      if (matched && isBotChatRowTerminal(matched)) {
        return null;
      }
      return liveSnapshot;
    }
  }
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const row = messages[i];
    if (row?.role !== "assistant" || row.botId !== botId) continue;
    if (targetConversationId && row.conversationId !== targetConversationId) continue;
    if (isBotChatRowTerminal(row)) continue;
    const phaseMeta = resolveBotChatPhaseMeta(row);
    if (phaseMeta.isInProgress) {
      const phase = resolveBotMessagePhase(row);
      return {
        botId,
        conversationId: row.conversationId,
        messageId: row.messageId,
        phase,
        label: formatBotProgressStageLabel(phase),
        heartbeat: false,
        hasOutput: row.content.trim().length > 0,
        startedAt: row.createdAt,
        updatedAt: row.createdAt,
      };
    }
  }
  return null;
}

function subscribeToProgress(notify: () => void): () => void {
  storeListeners.add(notify);
  return () => {
    storeListeners.delete(notify);
  };
}

export function useAnsweringBotIds(): string {
  return useSyncExternalStore(subscribeToProgress, () =>
    [...new Set([...activeByScope.values()].map((entry) => entry.botId))].sort().join("\0"),
  );
}

export function useBotChatProgress(
  botId: string | null,
  conversationId: string | null,
  messages: readonly BotChatMessageRow[],
): BotChatProgressSnapshot | null {
  const liveSnapshot = useSyncExternalStore(subscribeToProgress, () =>
    selectActiveProgressSnapshot(botId, conversationId),
  );
  return resolveActiveBotChatProgress(botId, conversationId, messages, liveSnapshot);
}
