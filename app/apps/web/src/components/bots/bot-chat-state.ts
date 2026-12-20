import {
  isFinalBotMessagePhase,
  type ParsedBotMessagePhase,
  parseBotMessagePhase,
} from "@codeden/contracts";
import type { BotChatMessageRow } from "./bots-api";

export interface BotChatStreamState {
  readonly messageId: string;
  readonly conversationId: string;
  readonly content: string;
  readonly seq: number;
  readonly startedAt: number;
}

export interface BotChatTerminalEvent {
  readonly messageId: string;
  readonly conversationId: string;
  readonly phase: ParsedBotMessagePhase;
}

export interface BotLatestMessagesRequest {
  readonly botId: string;
  readonly conversationId: string | null;
  readonly generation: number;
}

export interface OlderBotMessagesRequest {
  readonly conversationId: string;
  readonly generation: number;
  readonly beforeSeq: string;
}

export interface BotMessagesPageResponse {
  readonly conversationId: string | null;
  readonly messages: readonly BotChatMessageRow[];
  readonly hasMore: boolean;
  readonly nextBeforeSeq: string | null;
}

export interface BotTranscriptState {
  readonly botId: string;
  readonly conversationId: string | null;
  readonly rows: readonly BotChatMessageRow[];
  readonly olderCursor: string | null;
  readonly olderLoadGeneration: number;
  readonly olderRequest: OlderBotMessagesRequest | null;
}

export interface ApplyLatestMessagesResult {
  readonly state: BotTranscriptState;
  readonly applied: boolean;
  readonly resetGap: boolean;
}

export interface ApplyOlderMessagesResult {
  readonly state: BotTranscriptState;
  readonly applied: boolean;
}

export function createEmptyBotTranscript(botId: string, generation = 0): BotTranscriptState {
  return {
    botId,
    conversationId: null,
    rows: [],
    olderCursor: null,
    olderLoadGeneration: generation,
    olderRequest: null,
  };
}

export function hasOlderBotMessages(transcript: BotTranscriptState): boolean {
  return transcript.olderCursor !== null;
}

export function isLoadingOlderBotMessages(transcript: BotTranscriptState): boolean {
  return transcript.olderRequest !== null;
}

export function resolveBotMessagePhase(
  row: Pick<BotChatMessageRow, "phase">,
): ParsedBotMessagePhase {
  return parseBotMessagePhase(row.phase);
}

export function isBotMessageFinal(row: Pick<BotChatMessageRow, "phase">): boolean {
  return isFinalBotMessagePhase(parseBotMessagePhase(row.phase));
}

export function isBotMessageInProgress(row: Pick<BotChatMessageRow, "phase">): boolean {
  const phase = parseBotMessagePhase(row.phase);
  return phase === "pending" || phase === "pass1" || phase === "pass2";
}

export function parsePageSeqBigInt(raw: string | undefined): bigint | null {
  if (!raw || !/^\d+$/.test(raw)) return null;
  try {
    return BigInt(raw);
  } catch {
    return null;
  }
}

export function compareBotChatMessages(a: BotChatMessageRow, b: BotChatMessageRow): number {
  const aPageSeq = parsePageSeqBigInt(a.pageSeq);
  const bPageSeq = parsePageSeqBigInt(b.pageSeq);
  if (aPageSeq !== null && bPageSeq !== null && aPageSeq !== bPageSeq) {
    return aPageSeq < bPageSeq ? -1 : 1;
  }
  if (a.seq !== b.seq) return a.seq - b.seq;
  if (a.createdAt !== b.createdAt) return a.createdAt - b.createdAt;
  return a.messageId.localeCompare(b.messageId);
}

export function resolveBotMessagesTarget(
  state: Pick<BotTranscriptState, "botId" | "conversationId" | "olderLoadGeneration">,
  req: BotLatestMessagesRequest,
  resp: Pick<BotMessagesPageResponse, "conversationId">,
): string | null {
  if (req.botId !== state.botId) return null;
  if (req.generation !== state.olderLoadGeneration) return null;
  if (req.conversationId !== state.conversationId) return null;
  const respConvId = resp.conversationId?.trim() || null;
  if (req.conversationId !== null) {
    return respConvId === null || respConvId === req.conversationId ? req.conversationId : null;
  }
  return respConvId;
}

export function filterBotMessagesByConversation(
  rows: readonly BotChatMessageRow[],
  targetConversationId: string,
  targetBotId?: string,
): BotChatMessageRow[] {
  if (!targetConversationId) return [];
  return rows.filter(
    (row) =>
      row.conversationId === targetConversationId &&
      (!targetBotId || !row.botId || row.botId === targetBotId),
  );
}

function readContentRevision(row: BotChatMessageRow): number {
  return typeof row.contentRevision === "number" && Number.isFinite(row.contentRevision)
    ? row.contentRevision
    : 0;
}

function preserveAuxiliaryFields(
  winner: BotChatMessageRow,
  loser: BotChatMessageRow,
): BotChatMessageRow {
  const winnerHasTools = Boolean(winner.toolEvents && winner.toolEvents.length > 0);
  const loserHasTools = Boolean(loser.toolEvents && loser.toolEvents.length > 0);
  const nextToolEvents = winnerHasTools
    ? winner.toolEvents
    : loserHasTools
      ? loser.toolEvents
      : winner.toolEvents;
  const nextPageSeq = winner.pageSeq ?? loser.pageSeq;
  if (nextToolEvents === winner.toolEvents && nextPageSeq === winner.pageSeq) {
    return winner;
  }
  return {
    ...winner,
    ...(nextToolEvents !== undefined ? { toolEvents: nextToolEvents } : {}),
    ...(nextPageSeq !== undefined ? { pageSeq: nextPageSeq } : {}),
  };
}

export function pickBotChatMessage(
  local: BotChatMessageRow | undefined,
  incoming: BotChatMessageRow,
): BotChatMessageRow {
  if (!local) return incoming;
  const localRev = readContentRevision(local);
  const incomingRev = readContentRevision(incoming);
  if (incomingRev !== localRev) {
    const winner = incomingRev > localRev ? incoming : local;
    const loser = winner === incoming ? local : incoming;
    return preserveAuxiliaryFields(winner, loser);
  }
  const localFinal = isBotMessageFinal(local);
  const incomingFinal = isBotMessageFinal(incoming);
  if (localFinal && !incomingFinal) {
    return preserveAuxiliaryFields(local, incoming);
  }
  return preserveAuxiliaryFields(incoming, local);
}

export function mergeBotChatMessages(
  existing: readonly BotChatMessageRow[],
  incoming: readonly BotChatMessageRow[],
): BotChatMessageRow[] {
  const byId = new Map<string, BotChatMessageRow>();
  for (const row of existing) {
    const current = byId.get(row.messageId);
    byId.set(row.messageId, pickBotChatMessage(current, row));
  }
  for (const row of incoming) {
    const current = byId.get(row.messageId);
    byId.set(row.messageId, pickBotChatMessage(current, row));
  }
  return [...byId.values()].sort(compareBotChatMessages);
}

export function shouldReleaseBotStream(
  stream: BotChatStreamState | null,
  merged: readonly BotChatMessageRow[],
  terminal: BotChatTerminalEvent | null,
): boolean {
  if (!stream) return false;
  if (
    terminal &&
    terminal.messageId === stream.messageId &&
    terminal.conversationId === stream.conversationId &&
    isFinalBotMessagePhase(terminal.phase)
  ) {
    return true;
  }
  const row = merged.find((item) => item.messageId === stream.messageId);
  return Boolean(row && row.conversationId === stream.conversationId && isBotMessageFinal(row));
}

function minPageSeqBigInt(rows: readonly BotChatMessageRow[]): bigint | null {
  let min: bigint | null = null;
  for (const row of rows) {
    const value = parsePageSeqBigInt(row.pageSeq);
    if (value !== null && (min === null || value < min)) {
      min = value;
    }
  }
  return min;
}

function maxPageSeqBigInt(rows: readonly BotChatMessageRow[]): bigint | null {
  let max: bigint | null = null;
  for (const row of rows) {
    const value = parsePageSeqBigInt(row.pageSeq);
    if (value !== null && (max === null || value > max)) {
      max = value;
    }
  }
  return max;
}

export function switchBotTranscript(
  prev: BotTranscriptState | undefined,
  nextBotId: string,
  nextConversationId: string | null = null,
): BotTranscriptState {
  return {
    botId: nextBotId,
    conversationId: nextConversationId,
    rows: [],
    olderCursor: null,
    olderLoadGeneration: (prev?.olderLoadGeneration ?? 0) + 1,
    olderRequest: null,
  };
}

export function applyLatestBotMessagesPage(
  state: BotTranscriptState,
  req: BotLatestMessagesRequest,
  resp: BotMessagesPageResponse,
): ApplyLatestMessagesResult {
  const target = resolveBotMessagesTarget(state, req, resp);
  if (!target) {
    return { state, applied: false, resetGap: false };
  }
  const filtered = filterBotMessagesByConversation(resp.messages, target, state.botId);
  const respOlderCursor = resp.hasMore && resp.nextBeforeSeq ? resp.nextBeforeSeq : null;

  if (state.rows.length === 0) {
    return {
      state: {
        ...state,
        conversationId: target,
        rows: mergeBotChatMessages([], filtered),
        olderCursor: respOlderCursor,
      },
      applied: true,
      resetGap: false,
    };
  }

  const incomingMin = minPageSeqBigInt(filtered);
  const incomingMax = maxPageSeqBigInt(filtered);
  const localMax = maxPageSeqBigInt(state.rows);
  const isGap = resp.hasMore && incomingMin !== null && localMax !== null && incomingMin > localMax;

  if (isGap) {
    return {
      state: {
        ...state,
        conversationId: target,
        rows: mergeBotChatMessages([], filtered),
        olderCursor: respOlderCursor,
        olderLoadGeneration: state.olderLoadGeneration + 1,
        olderRequest: null,
      },
      applied: true,
      resetGap: true,
    };
  }

  const retractableIds = findRetractablePendingIds(
    state.rows,
    filtered,
    resp.hasMore,
    incomingMin,
    incomingMax,
  );
  const survivingRows =
    retractableIds.size > 0
      ? state.rows.filter((row) => !retractableIds.has(row.messageId))
      : state.rows;

  const nextOlderCursor = !resp.hasMore
    ? null
    : localMax === null
      ? respOlderCursor
      : state.olderCursor;
  const cursorChanged = nextOlderCursor !== state.olderCursor;

  return {
    state: {
      ...state,
      conversationId: target,
      rows: mergeBotChatMessages(survivingRows, filtered),
      olderCursor: nextOlderCursor,
      olderLoadGeneration: cursorChanged
        ? state.olderLoadGeneration + 1
        : state.olderLoadGeneration,
      olderRequest: cursorChanged ? null : state.olderRequest,
    },
    applied: true,
    resetGap: false,
  };
}

function findRetractablePendingIds(
  rows: readonly BotChatMessageRow[],
  incoming: readonly BotChatMessageRow[],
  hasMore: boolean,
  incomingMin: bigint | null,
  incomingMax: bigint | null,
): Set<string> {
  if (hasMore && incomingMax === null) return new Set();
  const sorted = [...rows].sort(compareBotChatMessages);
  const incomingIds = new Set(incoming.map((row) => row.messageId));
  const minSeq = incoming.reduce((m, r) => Math.min(m, r.seq), Number.POSITIVE_INFINITY);
  const maxSeq = incoming.reduce((m, r) => Math.max(m, r.seq), Number.NEGATIVE_INFINITY);
  const inWindow = (row: BotChatMessageRow): boolean => {
    if (!hasMore) return true;
    if (incomingMin === null) return false;
    const p = parsePageSeqBigInt(row.pageSeq);
    return p !== null ? p >= incomingMin : incoming.length > 0 && row.seq >= minSeq;
  };
  const newerThanIncoming = (row: BotChatMessageRow): boolean => {
    if (incoming.length === 0) return true;
    const p = parsePageSeqBigInt(row.pageSeq);
    return incomingMax !== null && p !== null ? p > incomingMax : row.seq > maxSeq;
  };
  const candidates = new Set<string>();
  for (let i = 0; i < sorted.length; i += 1) {
    const a = sorted[i];
    if (
      a?.role !== "assistant" ||
      resolveBotMessagePhase(a) !== "pending" ||
      incomingIds.has(a.messageId) ||
      !inWindow(a)
    ) {
      continue;
    }
    candidates.add(a.messageId);
    const u = i > 0 ? sorted[i - 1] : undefined;
    if (
      u &&
      u.role === "user" &&
      u.conversationId === a.conversationId &&
      u.seq < a.seq &&
      !incomingIds.has(u.messageId) &&
      inWindow(u)
    ) {
      candidates.add(u.messageId);
    }
  }
  return sorted.some((row) => !candidates.has(row.messageId) && newerThanIncoming(row))
    ? new Set()
    : candidates;
}

export function beginOlderBotMessagesRequest(state: BotTranscriptState): {
  readonly state: BotTranscriptState;
  readonly request: OlderBotMessagesRequest | null;
} {
  if (!state.conversationId || state.olderCursor === null || state.olderRequest !== null) {
    return { state, request: null };
  }
  const request: OlderBotMessagesRequest = {
    conversationId: state.conversationId,
    generation: state.olderLoadGeneration,
    beforeSeq: state.olderCursor,
  };
  return {
    state: {
      ...state,
      olderRequest: request,
    },
    request,
  };
}

function matchesOlderRequestToken(
  state: BotTranscriptState,
  token: OlderBotMessagesRequest,
): boolean {
  return (
    state.olderRequest !== null &&
    state.olderRequest.conversationId === token.conversationId &&
    state.olderRequest.generation === token.generation &&
    state.olderRequest.beforeSeq === token.beforeSeq &&
    state.conversationId === token.conversationId &&
    state.olderLoadGeneration === token.generation &&
    state.olderCursor === token.beforeSeq
  );
}

export function applyOlderBotMessagesPage(
  state: BotTranscriptState,
  token: OlderBotMessagesRequest,
  resp: BotMessagesPageResponse,
): ApplyOlderMessagesResult {
  if (!matchesOlderRequestToken(state, token)) {
    return { state, applied: false };
  }
  const respConvId = resp.conversationId?.trim() || null;
  if (respConvId !== null && respConvId !== token.conversationId) {
    return {
      state: {
        ...state,
        olderRequest: null,
      },
      applied: false,
    };
  }
  const filtered = filterBotMessagesByConversation(
    resp.messages,
    token.conversationId,
    state.botId,
  );
  const nextOlderCursor = resp.hasMore && resp.nextBeforeSeq ? resp.nextBeforeSeq : null;
  return {
    state: {
      ...state,
      rows: mergeBotChatMessages(state.rows, filtered),
      olderCursor: nextOlderCursor,
      olderRequest: null,
    },
    applied: true,
  };
}

export function failOlderBotMessagesRequest(
  state: BotTranscriptState,
  token: OlderBotMessagesRequest,
): BotTranscriptState {
  if (!matchesOlderRequestToken(state, token)) {
    return state;
  }
  return {
    ...state,
    olderRequest: null,
  };
}

export function resetBotTranscriptOnReconnect(state: BotTranscriptState): BotTranscriptState {
  return {
    ...state,
    olderLoadGeneration: state.olderLoadGeneration + 1,
    olderRequest: null,
  };
}

export function upsertLocalBotMessages(
  state: BotTranscriptState,
  conversationId: string,
  messages: readonly BotChatMessageRow[],
): BotTranscriptState {
  const target = conversationId.trim();
  if (!target) return state;
  const base =
    state.conversationId !== null && state.conversationId !== target
      ? switchBotTranscript(state, state.botId, target)
      : { ...state, conversationId: target };
  const filtered = filterBotMessagesByConversation(messages, target, base.botId);
  if (filtered.length === 0) return base;
  const existingIds = new Set(base.rows.map((row) => row.messageId));
  const addsNew = filtered.some((row) => !existingIds.has(row.messageId));
  return {
    ...base,
    rows: mergeBotChatMessages(base.rows, filtered),
    ...(addsNew ? { olderLoadGeneration: base.olderLoadGeneration + 1, olderRequest: null } : {}),
  };
}

export interface BotChatPhaseMeta {
  readonly phase: ParsedBotMessagePhase;
  readonly label: string;
  readonly tone: "idle" | "running" | "done" | "failed";
  readonly glyph: "queued" | "working" | "done" | "alert";
  readonly isFinal: boolean;
  readonly isInProgress: boolean;
  readonly promotesCodingCompletion: false;
}

export function resolveBotChatPhaseMeta(
  row: Pick<BotChatMessageRow, "phase" | "statusCode" | "isFinal">,
): BotChatPhaseMeta {
  const normalizedStatus = (row.statusCode ?? "").toLowerCase();
  const phase = resolveBotMessagePhase(row);
  if (
    phase === "failed" ||
    normalizedStatus === "failed" ||
    normalizedStatus === "error" ||
    normalizedStatus === "cancelled"
  ) {
    return {
      phase: "failed",
      label: "실패",
      tone: "failed",
      glyph: "alert",
      isFinal: true,
      isInProgress: false,
      promotesCodingCompletion: false,
    };
  }
  if (row.isFinal === true) {
    return {
      phase: phase === "done" ? "done" : phase,
      label: phase === "done" ? "응답 완료" : "응답 기록",
      tone: phase === "done" ? "done" : "idle",
      glyph: "done",
      isFinal: true,
      isInProgress: false,
      promotesCodingCompletion: false,
    };
  }
  if (phase === "pending") {
    return {
      phase: "pending",
      label: "대기 · 진행 중",
      tone: "idle",
      glyph: "queued",
      isFinal: false,
      isInProgress: true,
      promotesCodingCompletion: false,
    };
  }
  if (phase === "pass1") {
    return {
      phase: "pass1",
      label: "1단계 진행 중",
      tone: "running",
      glyph: "working",
      isFinal: false,
      isInProgress: true,
      promotesCodingCompletion: false,
    };
  }
  if (phase === "pass2") {
    return {
      phase: "pass2",
      label: "2단계 진행 중",
      tone: "running",
      glyph: "working",
      isFinal: false,
      isInProgress: true,
      promotesCodingCompletion: false,
    };
  }
  if (phase === "done") {
    return {
      phase: "done",
      label: "응답 완료",
      tone: "done",
      glyph: "done",
      isFinal: true,
      isInProgress: false,
      promotesCodingCompletion: false,
    };
  }
  return {
    phase,
    label: "응답 기록",
    tone: "idle",
    glyph: "done",
    isFinal: isFinalBotMessagePhase(phase),
    isInProgress: false,
    promotesCodingCompletion: false,
  };
}

export function isBotChatRowTerminal(
  row: Pick<BotChatMessageRow, "phase" | "statusCode" | "isFinal">,
): boolean {
  return row.isFinal === true || resolveBotChatPhaseMeta(row).isFinal;
}

export interface BotChatSpeaker {
  readonly kind: "user" | "assistant" | "system" | "tool";
  readonly label: string;
  readonly ownerId: string;
  readonly isBot: boolean;
  readonly avatarSeed: string | null;
}

interface BotSpeakerIdentity {
  readonly botId: string;
  readonly name: string;
  readonly avatarSeed?: string | null;
}

export function resolveBotChatSpeaker(
  msg: Pick<BotChatMessageRow, "role" | "botId">,
  activeBot: BotSpeakerIdentity,
  bots: readonly BotSpeakerIdentity[] = [],
): BotChatSpeaker {
  if (msg.role === "user") {
    return { kind: "user", label: "나", ownerId: "user", isBot: false, avatarSeed: null };
  }
  if (msg.role === "system") {
    return { kind: "system", label: "시스템", ownerId: "system", isBot: false, avatarSeed: null };
  }
  if (msg.role === "tool") {
    return { kind: "tool", label: "도구", ownerId: "tool", isBot: false, avatarSeed: null };
  }
  const ownerId = msg.botId || activeBot.botId;
  const matched =
    ownerId === activeBot.botId ? activeBot : bots.find((candidate) => candidate.botId === ownerId);
  const label = matched?.name ?? ownerId;
  return {
    kind: "assistant",
    label,
    ownerId,
    isBot: true,
    avatarSeed: matched?.avatarSeed ?? `${ownerId}:${label}`,
  };
}

export function formatBotChatTimestamp(epochMs: number): string {
  if (!Number.isFinite(epochMs) || epochMs <= 0) return "";
  const date = new Date(epochMs);
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const ss = String(date.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}
