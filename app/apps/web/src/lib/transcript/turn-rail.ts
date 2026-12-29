import { type Attachment, splitSender } from "@codeden/contracts";
import { type BotSpeakerIdentity, resolveBotChatSpeaker } from "@/components/bots/bot-chat-state";
import { sanitizeBotSummaryDisplay } from "@/components/bots/bot-summary-format";
import type { BotChatMessageRow, BotRoomMessageRow } from "@/components/bots/bots-api";
import { SIDE_CHAT_HEADER } from "@/components/thread/messages";
import {
  renderableDecisionEntries,
  stripRenderedA2UiFences,
} from "@/components/thread/session-decision-surface";
import { sanitizeAttachmentName } from "@/lib/attachments";
import { foldDigest } from "@/lib/orchestration";
import type { MessageKey, MessageParams } from "@/lib/i18n";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { summarizeWork, type TimelineRow } from "@/lib/transcript/timeline";
import type { TurnBookmarkRef } from "@/stores/turn-bookmarks";

const READING_COLUMN_WIDTH = 680;
const RAIL_OUTER_MARGIN = 8;
export const RAIL_HIT_WIDTH = 40;
const RAIL_BRIDGE_WIDTH = 8;
export const MIN_RAIL_GAP = RAIL_OUTER_MARGIN + RAIL_HIT_WIDTH + RAIL_BRIDGE_WIDTH;
const MIN_CARD_WIDTH = 208;
const MAX_CARD_WIDTH = 288;
const MIN_BESIDE_GAP =
  RAIL_OUTER_MARGIN + RAIL_HIT_WIDTH + RAIL_BRIDGE_WIDTH + MIN_CARD_WIDTH + RAIL_OUTER_MARGIN;
export const MOBILE_RAIL_BREAKPOINT = 768;
export const MIN_RAIL_HEIGHT = 122;
const THREE_LINE_MIN_HEIGHT = 142;
export const VERTICAL_SAFE_MARGIN = 12;
export const EARLIER_SLOT_HEIGHT = 24;
export const BACK_SLOT_HEIGHT = 28;
const COMPACT_MAX_TURNS = 15;
const COMPACT_PITCH = 12;
const MIN_SLOT_PITCH = 4;
const MAX_SLOTS = 120;
const MIN_HIT_HEIGHT = 28;
export const TICK_BASE_WIDTH = 8;
export const TICK_ACTIVE_WIDTH = 16;
export const TICK_MAX_WIDTH = 24;
const TICK_BASE_OPACITY = 0.68;
const FISHEYE_WIDTHS = [24, 20, 16, 14, 10, 8] as const;
const TITLE_MAX_GRAPHEMES = 120;
const PREVIEW_MAX_GRAPHEMES = 320;
const CARD_HEIGHT_TWO_LINES = 98;
const CARD_HEIGHT_THREE_LINES = 118;

export type TurnRailMode = "hidden" | "overlay" | "beside" | "mobile";

export interface TurnRailGeometry {
  readonly mode: TurnRailMode;
  readonly gap: number;
  readonly railX: number;
  readonly cardX: number;
  readonly cardWidth: number;
  readonly previewLines: 2 | 3;
  readonly cardHeight: number;
}

export interface TurnRailVerticalLayout {
  readonly visible: boolean;
  readonly slotCount: number;
  readonly startY: number;
  readonly span: number;
  readonly pitch: number;
  readonly hitTop: number;
  readonly hitHeight: number;
  readonly topReserve: number;
}

export interface TurnRailItem {
  readonly id: string;
  readonly scope: "session" | "bot" | "room";
  readonly threadId?: string;
  readonly turnId?: string;
  readonly messageId?: string;
  readonly anchorId: string;
  readonly rowKey: string;
  readonly firstRowIndex: number;
  readonly lastRowIndex: number;
  readonly title: string;
  readonly preview: string;
  readonly speakers?: readonly string[];
  readonly streaming: boolean;
  readonly workingOnly: boolean;
  readonly bookmarkRef: TurnBookmarkRef | null;
}

export interface TurnRailLabels {
  readonly streaming: string;
  readonly working: string;
  readonly failed: string;
  readonly interrupted: string;
  readonly noReply: string;
  readonly toolOnlyTitle: string;
  readonly replyFallbackTitle: string;
  readonly attachmentOnly: (name: string, count: number) => string;
  readonly attachmentCount: (count: number) => string;
}

export function buildTurnRailLabels(
  t: (key: MessageKey, params?: MessageParams) => string,
): TurnRailLabels {
  return {
    streaming: t("turnRail.streaming"),
    working: t("turnRail.working"),
    failed: t("turnRail.failed"),
    interrupted: t("turnRail.interrupted"),
    noReply: t("turnRail.noReply"),
    toolOnlyTitle: t("turnRail.toolOnlyTitle"),
    replyFallbackTitle: t("turnRail.replyFallbackTitle"),
    attachmentOnly: (name, count) => t("turnRail.attachmentOnly", { name, count }),
    attachmentCount: (count) => t("turnRail.attachmentCount", { count }),
  };
}

export function computeRailLayout({
  width,
  height,
  leftInset = 0,
  columnLeft,
  protrudingLeft,
}: {
  readonly width: number;
  readonly height: number;
  readonly leftInset?: number;
  readonly columnLeft?: number;
  readonly protrudingLeft?: number;
}): TurnRailGeometry {
  const symmetricR = (width - READING_COLUMN_WIDTH) / 2;
  const r = Math.min(
    symmetricR,
    columnLeft !== undefined && Number.isFinite(columnLeft) ? columnLeft : symmetricR,
    protrudingLeft !== undefined && Number.isFinite(protrudingLeft) ? protrudingLeft : symmetricR,
  );
  const gap = Math.floor(r - leftInset);
  const previewLines: 2 | 3 = height < THREE_LINE_MIN_HEIGHT ? 2 : 3;
  const cardHeight = previewLines === 2 ? CARD_HEIGHT_TWO_LINES : CARD_HEIGHT_THREE_LINES;
  if (
    !Number.isFinite(width) ||
    !Number.isFinite(height) ||
    gap < MIN_RAIL_GAP ||
    height < MIN_RAIL_HEIGHT
  ) {
    return {
      mode: "hidden",
      gap,
      railX: leftInset + RAIL_OUTER_MARGIN,
      cardX: leftInset + RAIL_OUTER_MARGIN + RAIL_HIT_WIDTH + RAIL_BRIDGE_WIDTH,
      cardWidth: MIN_CARD_WIDTH,
      previewLines,
      cardHeight,
    };
  }
  if (gap < MIN_BESIDE_GAP) {
    const railX = leftInset + RAIL_OUTER_MARGIN;
    const cardX = railX + RAIL_HIT_WIDTH + RAIL_BRIDGE_WIDTH;
    return {
      mode: "overlay",
      gap,
      railX,
      cardX,
      cardWidth: MIN_CARD_WIDTH,
      previewLines,
      cardHeight,
    };
  }
  const cardWidth = Math.min(MAX_CARD_WIDTH, gap - 64);
  const railX = leftInset + gap - cardWidth - 56;
  return {
    mode: "beside",
    gap,
    railX,
    cardX: railX + RAIL_HIT_WIDTH + RAIL_BRIDGE_WIDTH,
    cardWidth,
    previewLines,
    cardHeight,
  };
}

export function computeVerticalSlots(
  count: number,
  height: number,
  topReserve: number,
): TurnRailVerticalLayout {
  const top = VERTICAL_SAFE_MARGIN + topReserve;
  const available = height - VERTICAL_SAFE_MARGIN - top;
  if (count <= 1 || !Number.isFinite(height) || available < MIN_SLOT_PITCH) {
    return {
      visible: false,
      slotCount: 0,
      startY: top,
      span: 0,
      pitch: 0,
      hitTop: top,
      hitHeight: 0,
      topReserve,
    };
  }
  const maxByHeight = Math.max(1, Math.floor(available / MIN_SLOT_PITCH));
  if (count <= COMPACT_MAX_TURNS) {
    const pitch = Math.min(COMPACT_PITCH, available / count);
    const span = count * pitch;
    const startY = top + (available - span) / 2;
    const hitHeight = Math.max(MIN_HIT_HEIGHT, span);
    const hitTop = startY - (hitHeight - span) / 2;
    return {
      visible: true,
      slotCount: count,
      startY,
      span,
      pitch,
      hitTop,
      hitHeight,
      topReserve,
    };
  }
  const slotCount = Math.min(count, MAX_SLOTS, maxByHeight);
  const span = available;
  const pitch = span / slotCount;
  const hitHeight = Math.max(MIN_HIT_HEIGHT, span);
  const hitTop = top - (hitHeight - span) / 2;
  return {
    visible: true,
    slotCount,
    startY: top,
    span,
    pitch,
    hitTop,
    hitHeight,
    topReserve,
  };
}

export function slotRange(
  slotIndex: number,
  slotCount: number,
  totalCount: number,
): readonly [number, number] {
  if (slotCount <= 0 || totalCount <= 0) return [0, 0];
  const start = Math.floor((slotIndex * totalCount) / slotCount);
  const end = Math.floor(((slotIndex + 1) * totalCount) / slotCount);
  return [start, Math.max(start + 1, Math.min(totalCount, end))];
}

export function turnToSlot(turnIndex: number, slotCount: number, totalCount: number): number {
  if (slotCount <= 0 || totalCount <= 0) return 0;
  const clamped = Math.max(0, Math.min(totalCount - 1, turnIndex));
  return Math.max(
    0,
    Math.min(slotCount - 1, Math.ceil(((clamped + 1) * slotCount) / totalCount) - 1),
  );
}

export function pointerYToSlot(y: number, startY: number, span: number, slotCount: number): number {
  if (slotCount <= 1 || span <= 0) return 0;
  const raw = Math.floor(((y - startY) * slotCount) / span);
  return Math.max(0, Math.min(slotCount - 1, raw));
}

export function fisheyeWidth(distance: number): number {
  const idx = Math.min(Math.abs(Math.trunc(distance)), FISHEYE_WIDTHS.length - 1);
  return FISHEYE_WIDTHS[idx] ?? TICK_BASE_WIDTH;
}

export function fisheyeOpacity(width: number): number {
  const ratio = (width - TICK_BASE_WIDTH) / (TICK_MAX_WIDTH - TICK_BASE_WIDTH);
  return TICK_BASE_OPACITY + (1 - TICK_BASE_OPACITY) * Math.max(0, Math.min(1, ratio));
}

export function pickBucketRepresentativeIndex(
  start: number,
  end: number,
  activeIndex: number,
  isBookmarkedAt: (index: number) => boolean,
): number {
  if (activeIndex >= start && activeIndex < end) return activeIndex;
  for (let i = end - 1; i >= start; i--) {
    if (isBookmarkedAt(i)) return i;
  }
  return Math.floor((start + end) / 2);
}

export function pointInHoverTriangle(
  px: number,
  py: number,
  originX: number,
  originY: number,
  cardLeft: number,
  cardTop: number,
  cardBottom: number,
): boolean {
  if (px <= originX || px > cardLeft) return false;
  const sign = (x1: number, y1: number, x2: number, y2: number, x3: number, y3: number) =>
    (x1 - x3) * (y2 - y3) - (x2 - x3) * (y1 - y3);
  const d1 = sign(px, py, originX, originY, cardLeft, cardTop);
  const d2 = sign(px, py, cardLeft, cardTop, cardLeft, cardBottom);
  const d3 = sign(px, py, cardLeft, cardBottom, originX, originY);
  const hasNeg = d1 < 0 || d2 < 0 || d3 < 0;
  const hasPos = d1 > 0 || d2 > 0 || d3 > 0;
  return !(hasNeg && hasPos);
}

const graphemeSegmenter =
  typeof Intl !== "undefined" && typeof Intl.Segmenter === "function"
    ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
    : null;

export function truncateGraphemes(text: string, max: number): string {
  if (max <= 0 || text.length === 0) return "";
  if (text.length <= max) return text;
  if (graphemeSegmenter) {
    let out = "";
    let count = 0;
    for (const part of graphemeSegmenter.segment(text)) {
      if (count >= max) return out;
      out += part.segment;
      count += 1;
    }
    return out;
  }
  const chars = Array.from(text);
  return chars.length <= max ? text : chars.slice(0, max).join("");
}

function normalizeInlineText(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

function formatAttachmentTitle(attachments: readonly Attachment[], labels: TurnRailLabels): string {
  if (attachments.length === 0) return "";
  const named = attachments.find((a) => typeof a?.name === "string" && a.name.trim().length > 0);
  if (!named?.name) return labels.attachmentCount(attachments.length);
  const safe = sanitizeAttachmentName(named.name, "");
  if (!safe) return labels.attachmentCount(attachments.length);
  return attachments.length > 1 ? labels.attachmentOnly(safe, attachments.length - 1) : safe;
}

function isConfirmedId(id: string | undefined | null): id is string {
  if (!id) return false;
  const trimmed = id.trim();
  if (!trimmed) return false;
  return (
    !trimmed.startsWith("local-") &&
    !trimmed.startsWith("temp-") &&
    !trimmed.startsWith("optimistic-")
  );
}

interface SessionTurnDraft {
  turnId: string;
  anchorRow?: { anchorId: string; rowKey: string; rank: number };
  firstRowIndex: number;
  lastRowIndex: number;
  userTitle: string;
  assistantPreview: string;
  toolSummary: string;
  streaming: boolean;
  workingOnly: boolean;
  turnStatus?: string;
}

function anchorRank(type: TimelineRow["type"]): number {
  if (type === "user") return 1;
  if (type === "assistant") return 2;
  if (type === "work") return 3;
  if (type === "card") return 4;
  return 9;
}

function rowTurnId(row: TimelineRow, transcript: TranscriptState): string | null {
  if (row.type === "assistant" || row.type === "work") return row.turnId;
  if (row.type === "working" || row.type === "turn-end") return row.turn.id;
  if (row.type === "user" || row.type === "card") {
    return transcript.items[row.item.id]?.turnId ?? null;
  }
  return null;
}

function rowThreadId(row: TimelineRow, transcript: TranscriptState, fallback: string): string {
  if (row.type === "working" || row.type === "turn-end") return row.turn.threadId;
  if (row.type === "user" || row.type === "card" || row.type === "assistant") {
    return transcript.items[row.item.id]?.threadId ?? fallback;
  }
  const firstEntry = row.type === "work" ? row.entries[0] : undefined;
  return (firstEntry && transcript.items[firstEntry.id]?.threadId) || fallback;
}

type UserItem = Extract<TimelineRow, { type: "user" }>["item"];
type AssistantItem = Extract<TimelineRow, { type: "assistant" }>["item"];

const userTitleTextCache = new WeakMap<UserItem, string | null>();
const assistantPreviewCache = new WeakMap<AssistantItem, string>();

function extractUserTitle(
  row: Extract<TimelineRow, { type: "user" }>,
  labels: TurnRailLabels,
): string | null {
  const { item } = row;
  let cached = userTitleTextCache.get(item);
  if (cached === undefined) {
    const folded = foldDigest(item.input.text);
    if (folded.wake && item.input.attachments.length === 0) {
      cached = null;
    } else {
      const sender = splitSender(folded.text, item.input.from);
      const raw = item.sideChatDelivery ? folded.text.replace(SIDE_CHAT_HEADER, "") : sender.text;
      const clean = normalizeInlineText(raw);
      cached = clean.length > 0 ? truncateGraphemes(clean, TITLE_MAX_GRAPHEMES) : "";
    }
    userTitleTextCache.set(item, cached);
  }
  if (cached === null) return null;
  if (cached.length > 0) return cached;
  const attachmentLabel = formatAttachmentTitle(item.input.attachments, labels);
  if (attachmentLabel) return truncateGraphemes(attachmentLabel, TITLE_MAX_GRAPHEMES);
  return null;
}

function extractAssistantPreview(row: Extract<TimelineRow, { type: "assistant" }>): string {
  const { item } = row;
  const cached = assistantPreviewCache.get(item);
  if (cached !== undefined) return cached;
  const { genuiBlocks, text } = item;
  const decisionBlocks = (genuiBlocks ?? []).filter((block) => block.block.kind !== "report");
  const rendered = decisionBlocks.length > 0 ? renderableDecisionEntries(decisionBlocks) : [];
  const stripped = rendered.length > 0 ? stripRenderedA2UiFences(text, rendered) : text;
  const clean = normalizeInlineText(stripped);
  const preview = truncateGraphemes(clean, PREVIEW_MAX_GRAPHEMES);
  assistantPreviewCache.set(item, preview);
  return preview;
}

export function extractSessionTurnItems({
  rows,
  transcript,
  sessionId,
  threadId,
  labels,
}: {
  readonly rows: readonly TimelineRow[];
  readonly transcript: TranscriptState;
  readonly sessionId: string;
  readonly threadId: string;
  readonly labels: TurnRailLabels;
}): TurnRailItem[] {
  const drafts = new Map<string, SessionTurnDraft>();
  const order: string[] = [];

  for (let i = 0; i < rows.length; i++) {
    const row = rows[i];
    if (!row || row.type === "hook") continue;
    const tid = rowTurnId(row, transcript);
    if (!tid) continue;
    const rowThread = rowThreadId(row, transcript, threadId);
    if (rowThread !== threadId) continue;

    let draft = drafts.get(tid);
    if (!draft) {
      draft = {
        turnId: tid,
        firstRowIndex: i,
        lastRowIndex: i,
        userTitle: "",
        assistantPreview: "",
        toolSummary: "",
        streaming: false,
        workingOnly: false,
      };
      drafts.set(tid, draft);
      order.push(tid);
    }
    draft.lastRowIndex = i;

    if (row.type === "working") {
      draft.turnStatus = "running";
      draft.streaming = true;
      continue;
    }
    if (row.type === "turn-end") {
      draft.turnStatus = row.turn.status;
      continue;
    }

    if (row.type === "user") {
      const title = extractUserTitle(row, labels);
      if (title === null) continue;
      if (!draft.userTitle) draft.userTitle = title;
      const rank = anchorRank("user");
      if (!draft.anchorRow || rank < draft.anchorRow.rank) {
        draft.anchorRow = { anchorId: row.item.id, rowKey: row.key, rank };
      }
      continue;
    }

    if (row.type === "assistant") {
      const preview = extractAssistantPreview(row);
      if (preview) draft.assistantPreview = preview;
      if (row.streaming) draft.streaming = true;
      const rank = anchorRank("assistant");
      if (!draft.anchorRow || rank < draft.anchorRow.rank) {
        draft.anchorRow = { anchorId: row.item.id, rowKey: row.key, rank };
      }
      continue;
    }

    if (row.type === "work") {
      const publicEntries = row.entries.filter((e) => e.kind !== "hook_run");
      if (publicEntries.length === 0) continue;
      if (!draft.toolSummary) {
        draft.toolSummary = normalizeInlineText(summarizeWork(publicEntries));
      }
      if (row.live) draft.workingOnly = true;
      const firstId = publicEntries[0]?.id;
      const rank = anchorRank("work");
      if (firstId && (!draft.anchorRow || rank < draft.anchorRow.rank)) {
        draft.anchorRow = { anchorId: firstId, rowKey: row.key, rank };
      }
      continue;
    }

    if (row.type === "card" && row.item.kind === "error") {
      const rank = anchorRank("card");
      if (!draft.anchorRow || rank < draft.anchorRow.rank) {
        draft.anchorRow = { anchorId: row.item.id, rowKey: row.key, rank };
      }
      if (!draft.assistantPreview) {
        draft.assistantPreview = labels.failed;
      }
    }
  }

  const items: TurnRailItem[] = [];
  for (const tid of order) {
    const draft = drafts.get(tid);
    if (!draft?.anchorRow) continue;
    const isWorking = draft.workingOnly && !draft.assistantPreview;
    const isStreaming = draft.streaming || draft.turnStatus === "running";
    const title =
      draft.userTitle ||
      truncateGraphemes(
        draft.assistantPreview ? labels.replyFallbackTitle : labels.toolOnlyTitle,
        TITLE_MAX_GRAPHEMES,
      );
    const preview =
      draft.assistantPreview ||
      truncateGraphemes(
        isStreaming
          ? isWorking
            ? labels.working
            : labels.streaming
          : draft.toolSummary ||
              (draft.turnStatus === "failed"
                ? labels.failed
                : draft.turnStatus === "interrupted"
                  ? labels.interrupted
                  : labels.noReply),
        PREVIEW_MAX_GRAPHEMES,
      );
    items.push({
      id: `${sessionId}:${threadId}:${draft.turnId}`,
      scope: "session",
      threadId,
      turnId: draft.turnId,
      anchorId: draft.anchorRow.anchorId,
      rowKey: draft.anchorRow.rowKey,
      firstRowIndex: draft.firstRowIndex,
      lastRowIndex: draft.lastRowIndex,
      title,
      preview,
      streaming: isStreaming || isWorking,
      workingOnly: isWorking,
      bookmarkRef: isConfirmedId(draft.turnId)
        ? {
            scope: { kind: "session", sessionId, threadId },
            target: { kind: "turn", turnId: draft.turnId },
          }
        : null,
    });
  }
  return items;
}

export function extractBotTurnItems({
  messages,
  activeBot,
  bots,
  streamingMessage,
  hasActiveProgress,
  labels,
}: {
  readonly messages: readonly BotChatMessageRow[];
  readonly activeBot: BotSpeakerIdentity;
  readonly bots: readonly BotSpeakerIdentity[];
  readonly streamingMessage?: {
    readonly messageId?: string;
    readonly conversationId?: string | null;
    readonly content: string;
  } | null;
  readonly hasActiveProgress?: boolean;
  readonly labels: TurnRailLabels;
}): TurnRailItem[] {
  const items: Array<{
    id: string;
    conversationId: string;
    messageId: string;
    title: string;
    preview: string;
    streaming: boolean;
    failed: boolean;
    interrupted: boolean;
    index: number;
  }> = [];

  for (let i = 0; i < messages.length; i++) {
    const msg = messages[i];
    if (!msg) continue;
    const speaker = resolveBotChatSpeaker(msg, activeBot, bots);
    if (speaker.kind === "user") {
      const clean = normalizeInlineText(msg.content);
      items.push({
        id: `${activeBot.botId}:${msg.conversationId}:${msg.messageId}`,
        conversationId: msg.conversationId,
        messageId: msg.messageId,
        title: truncateGraphemes(clean || labels.replyFallbackTitle, TITLE_MAX_GRAPHEMES),
        preview: "",
        streaming: false,
        failed: false,
        interrupted: false,
        index: i,
      });
      continue;
    }
    const current = items.at(-1);
    if (!current || speaker.kind !== "assistant") continue;
    if (msg.conversationId !== current.conversationId) continue;
    const clean = normalizeInlineText(sanitizeBotSummaryDisplay(msg.content));
    if (clean) current.preview = truncateGraphemes(clean, PREVIEW_MAX_GRAPHEMES);
    if (msg.phase === "pending" || msg.phase === "pass1" || msg.phase === "pass2") {
      current.streaming = true;
    }
    if (msg.phase === "failed") current.failed = true;
    if (msg.statusCode === "cancelled" || msg.statusCode === "interrupted") {
      current.interrupted = true;
    }
  }

  const last = items.at(-1);
  if (last) {
    if (
      streamingMessage &&
      (!streamingMessage.conversationId || streamingMessage.conversationId === last.conversationId)
    ) {
      const clean = normalizeInlineText(sanitizeBotSummaryDisplay(streamingMessage.content));
      if (clean) last.preview = truncateGraphemes(clean, PREVIEW_MAX_GRAPHEMES);
      last.streaming = true;
    } else if (hasActiveProgress) {
      last.streaming = true;
    }
  }

  return items.map((entry, idx) => {
    const nextEntry = items[idx + 1];
    return {
      id: entry.id,
      scope: "bot",
      messageId: entry.messageId,
      anchorId: entry.messageId,
      rowKey: `bot-chat-msg-${entry.messageId}`,
      firstRowIndex: entry.index,
      lastRowIndex: nextEntry ? nextEntry.index - 1 : messages.length - 1,
      title: entry.title,
      preview:
        entry.preview ||
        (entry.streaming
          ? labels.streaming
          : entry.failed
            ? labels.failed
            : entry.interrupted
              ? labels.interrupted
              : labels.noReply),
      streaming: entry.streaming,
      workingOnly: false,
      bookmarkRef:
        isConfirmedId(entry.conversationId) && isConfirmedId(entry.messageId)
          ? {
              scope: {
                kind: "bot",
                botId: activeBot.botId,
                conversationId: entry.conversationId,
              },
              target: { kind: "message", messageId: entry.messageId },
            }
          : null,
    };
  });
}

export function extractRoomTurnItems({
  messages,
  roomId,
  resolveBotName,
  activeChainRunning,
  labels,
}: {
  readonly messages: readonly BotRoomMessageRow[];
  readonly roomId: string;
  readonly resolveBotName?: (botId: string) => string | undefined;
  readonly activeChainRunning?: boolean;
  readonly labels: TurnRailLabels;
}): TurnRailItem[] {
  const entries: Array<{
    id: string;
    messageId: string;
    turnSeq: number | null;
    title: string;
    preview: string;
    speakers: string[];
    streaming: boolean;
    failed: boolean;
    interrupted: boolean;
    firstIndex: number;
    lastIndex: number;
  }> = [];

  for (let i = 0; i < messages.length; i++) {
    const msg = messages[i];
    if (!msg) continue;
    if (msg.roomId && msg.roomId !== roomId) continue;
    const role = msg.senderRole.trim().toLowerCase();
    if (role === "user" || role === "owner") {
      const clean = normalizeInlineText(msg.content);
      entries.push({
        id: `room:${roomId}:${msg.messageId}`,
        messageId: msg.messageId,
        turnSeq: typeof msg.turnSeq === "number" ? msg.turnSeq : null,
        title: truncateGraphemes(clean || labels.replyFallbackTitle, TITLE_MAX_GRAPHEMES),
        preview: "",
        speakers: [],
        streaming: false,
        failed: false,
        interrupted: false,
        firstIndex: i,
        lastIndex: i,
      });
      continue;
    }

    if (entries.length === 0) continue;
    const msgTurnSeq = typeof msg.turnSeq === "number" ? msg.turnSeq : null;
    let target: (typeof entries)[number] | undefined;
    if (msgTurnSeq === null) {
      target = entries.at(-1);
    } else {
      for (let j = entries.length - 1; j >= 0; j--) {
        const candidate = entries[j];
        if (candidate?.turnSeq === msgTurnSeq) {
          target = candidate;
          break;
        }
      }
      if (!target) {
        const latest = entries.at(-1);
        if (latest && latest.turnSeq === null) {
          target = latest;
          target.turnSeq = msgTurnSeq;
        }
      }
    }
    if (!target) continue;
    target.lastIndex = Math.max(target.lastIndex, i);
    if (role !== "assistant") continue;

    const speaker = (
      (msg.senderBotId ? resolveBotName?.(msg.senderBotId) : null) ??
      msg.senderBotId ??
      msg.authorRef ??
      ""
    ).trim();
    if (speaker && !target.speakers.includes(speaker)) {
      target.speakers.push(speaker);
    }

    const clean = normalizeInlineText(sanitizeBotSummaryDisplay(msg.content));
    if (clean) target.preview = truncateGraphemes(clean, PREVIEW_MAX_GRAPHEMES);

    const status = msg.status?.trim().toLowerCase() ?? "";
    if (
      status === "pending" ||
      status === "running" ||
      status === "streaming" ||
      status === "pass1" ||
      status === "pass2"
    ) {
      target.streaming = true;
    }
    if (status === "failed" || status === "error") target.failed = true;
    if (status === "cancelled" || status === "interrupted") target.interrupted = true;
  }

  const last = entries.at(-1);
  if (last && activeChainRunning) {
    last.streaming = true;
  }

  return entries.map((entry, idx) => {
    const nextEntry = entries[idx + 1];
    return {
      id: entry.id,
      scope: "room",
      messageId: entry.messageId,
      anchorId: entry.messageId,
      rowKey: `room-message-${entry.messageId}`,
      firstRowIndex: entry.firstIndex,
      lastRowIndex: nextEntry ? Math.max(entry.lastIndex, nextEntry.firstIndex - 1) : messages.length - 1,
      title: entry.title,
      preview:
        entry.preview ||
        (entry.streaming
          ? labels.streaming
          : entry.failed
            ? labels.failed
            : entry.interrupted
              ? labels.interrupted
              : labels.noReply),
      ...(entry.speakers.length > 0 ? { speakers: entry.speakers } : {}),
      streaming: entry.streaming,
      workingOnly: false,
      bookmarkRef:
        isConfirmedId(roomId) && isConfirmedId(entry.messageId)
          ? {
              scope: { kind: "room", roomId },
              target: { kind: "message", messageId: entry.messageId },
            }
          : null,
    };
  });
}

export function resolveActiveTurnIdFromRowIndex(
  items: readonly TurnRailItem[],
  rowIndex: number,
  stickToEnd: boolean,
): string | null {
  const first = items[0];
  if (!first) return null;
  if (stickToEnd) return items.at(-1)?.id ?? null;
  let candidate = first;
  for (const item of items) {
    if (item.firstRowIndex <= rowIndex) candidate = item;
    else break;
  }
  return candidate.id;
}
