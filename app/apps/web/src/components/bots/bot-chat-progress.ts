import { useCallback, useSyncExternalStore } from "react";
import {
  isBotMessageFinal,
  isBotMessageInProgress,
  resolveBotMessagePhase,
} from "./bot-chat-state";
import type { BotChatMessageRow } from "./bots-api";

export interface BotChatProgressPayload {
  readonly botId: string;
  readonly conversationId: string;
  readonly messageId: string;
  readonly phase: string;
  readonly label: string;
  readonly heartbeat: boolean;
  readonly hasOutput: boolean;
  readonly invocationId?: string | null;
  readonly parentInvocationId?: string | null;
}

export interface BotChatProgressEvent {
  readonly type: "bot.chat.progress";
  readonly payload: BotChatProgressPayload;
  readonly ts: string;
}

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

const MAX_TERMINAL_IDS = 256;
const activeByBotId = new Map<string, BotChatProgressSnapshot>();
const terminalMessageIds = new Set<string>();
const storeListeners = new Set<() => void>();

function emitChange(): void {
  for (const listener of storeListeners) listener();
}

function parseEventEpoch(ts: string): number {
  const parsed = Date.parse(ts);
  return Number.isFinite(parsed) ? parsed : Date.now();
}

function rememberTerminal(messageId: string): void {
  if (!messageId) return;
  terminalMessageIds.add(messageId);
  while (terminalMessageIds.size > MAX_TERMINAL_IDS) {
    const oldest = terminalMessageIds.values().next().value;
    if (oldest === undefined) break;
    terminalMessageIds.delete(oldest);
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
  const p = event.payload;
  if (!p.botId || !p.messageId) return;
  if (terminalMessageIds.has(p.messageId)) return;
  const eventAt = parseEventEpoch(event.ts);
  const existing = activeByBotId.get(p.botId);
  const sameTurn = existing && existing.messageId === p.messageId;
  const startedAt = sameTurn ? existing.startedAt : eventAt;
  const next: BotChatProgressSnapshot = {
    botId: p.botId,
    conversationId: p.conversationId,
    messageId: p.messageId,
    phase: p.phase || "working",
    label: p.label.trim() || formatBotProgressStageLabel(p.phase),
    heartbeat: p.heartbeat,
    hasOutput: p.hasOutput,
    startedAt,
    updatedAt: Math.max(startedAt, eventAt),
  };
  activeByBotId.set(p.botId, next);
  emitChange();
}

export function recordBotChatTerminal(botId: string, messageId: string): void {
  if (!messageId) return;
  rememberTerminal(messageId);
  const existing = activeByBotId.get(botId);
  if (existing && existing.messageId === messageId) {
    activeByBotId.delete(botId);
    emitChange();
  }
}

export function resetBotChatProgressStore(): void {
  activeByBotId.clear();
  terminalMessageIds.clear();
  emitChange();
}

export function resolveActiveBotChatProgress(
  botId: string | null,
  messages: readonly BotChatMessageRow[],
  liveSnapshot: BotChatProgressSnapshot | null,
): BotChatProgressSnapshot | null {
  if (!botId) return null;
  if (liveSnapshot && liveSnapshot.botId === botId) {
    const matched = messages.find((row) => row.messageId === liveSnapshot.messageId);
    if (matched && isBotMessageFinal(matched)) {
      return null;
    }
    return liveSnapshot;
  }
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const row = messages[i];
    if (row?.role !== "assistant" || row.botId !== botId) continue;
    if (isBotMessageInProgress(row)) {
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

export function useBotChatProgress(
  botId: string | null,
  messages: readonly BotChatMessageRow[],
): BotChatProgressSnapshot | null {
  const subscribe = useCallback((notify: () => void) => {
    storeListeners.add(notify);
    return () => {
      storeListeners.delete(notify);
    };
  }, []);
  const liveSnapshot = useSyncExternalStore(subscribe, () =>
    botId ? (activeByBotId.get(botId) ?? null) : null,
  );
  return resolveActiveBotChatProgress(botId, messages, liveSnapshot);
}
