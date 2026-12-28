import {
  ImageMediaType,
  MAX_ATTACHMENTS_PER_MESSAGE,
  MAX_TOTAL_ATTACHMENT_BYTES,
} from "@codeden/contracts";
import type { ComposerAttachment } from "@/stores/composer";

export type ComposerSegment =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "chip"; readonly id: string };

export interface ComposerSelection {
  readonly anchor: number;
  readonly focus: number;
}

export interface ComposerDocument {
  readonly segments: readonly ComposerSegment[];
  readonly attachments: readonly ComposerAttachment[];
  readonly selection: ComposerSelection;
}

export interface ComposerDocHistory {
  readonly undo: readonly ComposerDocument[];
  readonly redo: readonly ComposerDocument[];
}

export function isNumberableImage(attachment: ComposerAttachment): boolean {
  if (attachment.type !== "image") return false;
  return ImageMediaType.safeParse(attachment.mediaType).success;
}

export function imageRankMap(attachments: readonly ComposerAttachment[]): Map<string, number> {
  const ranks = new Map<string, number>();
  let next = 1;
  for (const attachment of attachments) {
    if (isNumberableImage(attachment)) {
      ranks.set(attachment.id, next);
      next += 1;
    }
  }
  return ranks;
}

export function imageRankOf(
  attachments: readonly ComposerAttachment[],
  attachmentId: string,
): number | null {
  return imageRankMap(attachments).get(attachmentId) ?? null;
}

function normalizeSegments(segments: readonly ComposerSegment[]): ComposerSegment[] {
  const out: ComposerSegment[] = [];
  for (const seg of segments) {
    if (seg.kind === "text") {
      if (seg.text.length === 0) continue;
      const last = out[out.length - 1];
      if (last && last.kind === "text") {
        out[out.length - 1] = { kind: "text", text: last.text + seg.text };
      } else {
        out.push({ kind: "text", text: seg.text });
      }
    } else {
      out.push({ kind: "chip", id: seg.id });
    }
  }
  return out;
}

function segmentsFromPlainText(text: string): ComposerSegment[] {
  return text.length > 0 ? [{ kind: "text", text }] : [];
}

export function syncSegmentsWithAttachments(
  segments: readonly ComposerSegment[],
  attachments: readonly ComposerAttachment[],
): ComposerSegment[] {
  const validIds = new Set<string>();
  for (const attachment of attachments) {
    if (isNumberableImage(attachment)) {
      validIds.add(attachment.id);
    }
  }
  const seen = new Set<string>();
  const filtered: ComposerSegment[] = [];
  for (const seg of segments) {
    if (seg.kind === "chip") {
      if (!validIds.has(seg.id) || seen.has(seg.id)) continue;
      seen.add(seg.id);
    }
    filtered.push(seg);
  }
  return normalizeSegments(filtered);
}

export function rebuildSegmentsWithChips(
  text: string,
  attachments: readonly ComposerAttachment[],
): ComposerSegment[] | undefined {
  const rankToId = new Map<number, string>();
  const orderedIds: string[] = [];
  let rank = 1;
  for (const attachment of attachments) {
    if (isNumberableImage(attachment)) {
      rankToId.set(rank, attachment.id);
      orderedIds.push(attachment.id);
      rank += 1;
    }
  }
  if (orderedIds.length === 0) return undefined;
  const parsed: ComposerSegment[] = [];
  const placed = new Set<string>();
  const tokenPattern = /\[Image #(\d+)\]/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null = tokenPattern.exec(text);
  while (match !== null) {
    const parsedRank = Number.parseInt(match[1] ?? "", 10);
    const id = rankToId.get(parsedRank);
    if (id && !placed.has(id)) {
      if (match.index > lastIndex) {
        parsed.push({ kind: "text", text: text.slice(lastIndex, match.index) });
      }
      parsed.push({ kind: "chip", id });
      placed.add(id);
      lastIndex = match.index + match[0].length;
    }
    match = tokenPattern.exec(text);
  }
  if (lastIndex < text.length) {
    parsed.push({ kind: "text", text: text.slice(lastIndex) });
  }
  const missingChips: ComposerSegment[] = [];
  for (const id of orderedIds) {
    if (!placed.has(id)) {
      missingChips.push({ kind: "chip", id });
    }
  }
  return normalizeSegments([...missingChips, ...parsed]);
}

function decodedBase64Bytes(data: string | undefined): number {
  if (!data) return 0;
  const trimmed = data.trim();
  if (trimmed.length === 0) return 0;
  const padding = trimmed.endsWith("==") ? 2 : trimmed.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor((trimmed.length * 3) / 4) - padding);
}

export function segmentLength(seg: ComposerSegment): number {
  return seg.kind === "chip" ? 1 : seg.text.length;
}

export function docLength(segments: readonly ComposerSegment[]): number {
  let total = 0;
  for (const seg of segments) {
    total += segmentLength(seg);
  }
  return total;
}

const graphemeSegmenter =
  typeof Intl !== "undefined" && typeof Intl.Segmenter === "function"
    ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
    : null;

function textBoundaries(text: string): number[] {
  const bounds: number[] = [0];
  if (graphemeSegmenter) {
    for (const part of graphemeSegmenter.segment(text)) {
      bounds.push(part.index + part.segment.length);
    }
    return bounds;
  }
  let i = 0;
  while (i < text.length) {
    const code = text.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        i += 2;
        bounds.push(i);
        continue;
      }
    }
    i += 1;
    bounds.push(i);
  }
  return bounds;
}

function logicalBoundaries(segments: readonly ComposerSegment[]): number[] {
  const bounds: number[] = [0];
  let cursor = 0;
  for (const seg of segments) {
    if (seg.kind === "chip") {
      cursor += 1;
      bounds.push(cursor);
    } else {
      const inner = textBoundaries(seg.text);
      for (let i = 1; i < inner.length; i += 1) {
        const value = inner[i];
        if (value !== undefined) {
          bounds.push(cursor + value);
        }
      }
      cursor += seg.text.length;
    }
  }
  return bounds;
}

export function clampBoundary(segments: readonly ComposerSegment[], rawOffset: number): number {
  const total = docLength(segments);
  const clamped = Math.max(0, Math.min(total, rawOffset));
  const bounds = logicalBoundaries(segments);
  let best = bounds[0] ?? 0;
  let bestDist = Math.abs(clamped - best);
  for (let i = 1; i < bounds.length; i += 1) {
    const candidate = bounds[i];
    if (candidate === undefined) continue;
    const dist = Math.abs(clamped - candidate);
    if (dist < bestDist) {
      best = candidate;
      bestDist = dist;
    }
  }
  return best;
}

function clampSelection(
  segments: readonly ComposerSegment[],
  selection: ComposerSelection,
): ComposerSelection {
  return {
    anchor: clampBoundary(segments, selection.anchor),
    focus: clampBoundary(segments, selection.focus),
  };
}

export function serializeSegments(
  segments: readonly ComposerSegment[],
  attachments: readonly ComposerAttachment[],
): string {
  const ranks = imageRankMap(attachments);
  let out = "";
  for (const seg of segments) {
    if (seg.kind === "text") {
      out += seg.text;
    } else {
      const rank = ranks.get(seg.id);
      if (rank !== undefined) {
        out += `[Image #${rank}]`;
      }
    }
  }
  return out;
}

export function resolveDocument(
  text: string,
  attachments: readonly ComposerAttachment[],
  segments?: readonly ComposerSegment[],
  selection?: ComposerSelection,
): ComposerDocument {
  const baseSegments =
    segments !== undefined
      ? syncSegmentsWithAttachments(segments, attachments)
      : segmentsFromPlainText(text);
  const fallbackCaret = docLength(baseSegments);
  const rawSelection = selection ?? { anchor: fallbackCaret, focus: fallbackCaret };
  return {
    segments: baseSegments,
    attachments: [...attachments],
    selection: clampSelection(baseSegments, rawSelection),
  };
}

function splitAtBoundary(
  segments: readonly ComposerSegment[],
  boundary: number,
): { before: ComposerSegment[]; after: ComposerSegment[] } {
  const at = clampBoundary(segments, boundary);
  const before: ComposerSegment[] = [];
  const after: ComposerSegment[] = [];
  let cursor = 0;
  for (const seg of segments) {
    const len = segmentLength(seg);
    const end = cursor + len;
    if (end <= at) {
      before.push(seg);
    } else if (cursor >= at) {
      after.push(seg);
    } else if (seg.kind === "text") {
      const splitOffset = at - cursor;
      const left = seg.text.slice(0, splitOffset);
      const right = seg.text.slice(splitOffset);
      if (left.length > 0) before.push({ kind: "text", text: left });
      if (right.length > 0) after.push({ kind: "text", text: right });
    }
    cursor = end;
  }
  return { before: normalizeSegments(before), after: normalizeSegments(after) };
}

function chipBeforeBoundary(
  segments: readonly ComposerSegment[],
  boundary: number,
): string | null {
  let cursor = 0;
  for (const seg of segments) {
    const len = segmentLength(seg);
    if (seg.kind === "chip" && cursor + len === boundary) {
      return seg.id;
    }
    cursor += len;
  }
  return null;
}

function chipAfterBoundary(
  segments: readonly ComposerSegment[],
  boundary: number,
): string | null {
  let cursor = 0;
  for (const seg of segments) {
    if (seg.kind === "chip" && cursor === boundary) {
      return seg.id;
    }
    cursor += segmentLength(seg);
  }
  return null;
}

export function insertFilesAtBoundary(
  doc: ComposerDocument,
  incoming: readonly ComposerAttachment[],
  boundary: number,
  options?: { readonly bypassLimits?: boolean },
): {
  doc: ComposerDocument;
  accepted: ComposerAttachment[];
  rejectedCount: number;
  rejectedSizeCount: number;
} {
  const bypassLimits = options?.bypassLimits === true;
  const existingIds = new Set(doc.attachments.map((item) => item.id));
  const remainingSlots = Math.max(0, MAX_ATTACHMENTS_PER_MESSAGE - doc.attachments.length);
  let totalBytes = doc.attachments.reduce(
    (sum, item) => sum + decodedBase64Bytes(item.data),
    0,
  );
  const accepted: ComposerAttachment[] = [];
  let rejectedCount = 0;
  let rejectedSizeCount = 0;
  for (const item of incoming) {
    if (existingIds.has(item.id)) continue;
    if (!bypassLimits && accepted.length >= remainingSlots) {
      rejectedCount += 1;
      continue;
    }
    const itemBytes = decodedBase64Bytes(item.data);
    if (!bypassLimits && totalBytes + itemBytes > MAX_TOTAL_ATTACHMENT_BYTES) {
      rejectedSizeCount += 1;
      continue;
    }
    existingIds.add(item.id);
    accepted.push(item);
    totalBytes += itemBytes;
  }
  if (accepted.length === 0) {
    return { doc, accepted, rejectedCount, rejectedSizeCount };
  }
  const chips: ComposerSegment[] = accepted
    .filter(isNumberableImage)
    .map((item) => ({ kind: "chip", id: item.id }));
  const nextAttachments = [...doc.attachments, ...accepted];
  if (chips.length === 0) {
    return {
      doc: {
        segments: doc.segments,
        attachments: nextAttachments,
        selection: doc.selection,
      },
      accepted,
      rejectedCount,
      rejectedSizeCount,
    };
  }
  const at = clampBoundary(doc.segments, boundary);
  const { before, after } = splitAtBoundary(doc.segments, at);
  const nextSegments = normalizeSegments([...before, ...chips, ...after]);
  const nextCaret = at + chips.length;
  return {
    doc: {
      segments: nextSegments,
      attachments: nextAttachments,
      selection: { anchor: nextCaret, focus: nextCaret },
    },
    accepted,
    rejectedCount,
    rejectedSizeCount,
  };
}

export function removeAttachmentAtomic(
  doc: ComposerDocument,
  attachmentId: string,
): ComposerDocument {
  const target = doc.attachments.find((item) => item.id === attachmentId);
  if (!target) return doc;
  const nextAttachments = doc.attachments.filter((item) => item.id !== attachmentId);
  if (!isNumberableImage(target)) {
    return {
      segments: doc.segments,
      attachments: nextAttachments,
      selection: doc.selection,
    };
  }
  let removedBeforeAnchor = 0;
  let removedBeforeFocus = 0;
  let cursor = 0;
  const kept: ComposerSegment[] = [];
  for (const seg of doc.segments) {
    if (seg.kind === "chip" && seg.id === attachmentId) {
      if (cursor < doc.selection.anchor) removedBeforeAnchor += 1;
      if (cursor < doc.selection.focus) removedBeforeFocus += 1;
      cursor += 1;
      continue;
    }
    kept.push(seg);
    cursor += segmentLength(seg);
  }
  const nextSegments = syncSegmentsWithAttachments(kept, nextAttachments);
  return {
    segments: nextSegments,
    attachments: nextAttachments,
    selection: clampSelection(nextSegments, {
      anchor: Math.max(0, doc.selection.anchor - removedBeforeAnchor),
      focus: Math.max(0, doc.selection.focus - removedBeforeFocus),
    }),
  };
}

export function replaceRangeAtomic(
  doc: ComposerDocument,
  start: number,
  end: number,
  plainText: string,
): ComposerDocument {
  const a = clampBoundary(doc.segments, start);
  const b = clampBoundary(doc.segments, end);
  const l = Math.min(a, b);
  const r = Math.max(a, b);
  const { before, after: afterLeft } = splitAtBoundary(doc.segments, l);
  const { before: removed, after } = splitAtBoundary(afterLeft, r - l);
  const removedChipIds = new Set<string>();
  for (const seg of removed) {
    if (seg.kind === "chip") {
      removedChipIds.add(seg.id);
    }
  }
  const inserted: ComposerSegment[] =
    plainText.length > 0 ? [{ kind: "text", text: plainText }] : [];
  const nextAttachments =
    removedChipIds.size > 0
      ? doc.attachments.filter((item) => !removedChipIds.has(item.id))
      : [...doc.attachments];
  const nextSegments = normalizeSegments([...before, ...inserted, ...after]);
  const nextCaret = l + plainText.length;
  return {
    segments: nextSegments,
    attachments: nextAttachments,
    selection: { anchor: nextCaret, focus: nextCaret },
  };
}

export function deleteBackwardAtomic(doc: ComposerDocument): ComposerDocument {
  const { anchor, focus } = doc.selection;
  if (anchor !== focus) {
    return replaceRangeAtomic(doc, anchor, focus, "");
  }
  if (anchor === 0) return doc;
  const chipId = chipBeforeBoundary(doc.segments, anchor);
  if (chipId) {
    return removeAttachmentAtomic(doc, chipId);
  }
  const bounds = logicalBoundaries(doc.segments);
  const idx = bounds.indexOf(anchor);
  const prev = idx > 0 ? (bounds[idx - 1] ?? 0) : 0;
  return replaceRangeAtomic(doc, prev, anchor, "");
}

export function deleteForwardAtomic(doc: ComposerDocument): ComposerDocument {
  const { anchor, focus } = doc.selection;
  if (anchor !== focus) {
    return replaceRangeAtomic(doc, anchor, focus, "");
  }
  const total = docLength(doc.segments);
  if (anchor >= total) return doc;
  const chipId = chipAfterBoundary(doc.segments, anchor);
  if (chipId) {
    return removeAttachmentAtomic(doc, chipId);
  }
  const bounds = logicalBoundaries(doc.segments);
  const idx = bounds.indexOf(anchor);
  const next = idx >= 0 && idx + 1 < bounds.length ? (bounds[idx + 1] ?? total) : total;
  return replaceRangeAtomic(doc, anchor, next, "");
}

export function triggerSliceAtCaret(
  segments: readonly ComposerSegment[],
  caret: number,
): { text: string; caret: number; segmentStart: number } {
  const at = clampBoundary(segments, caret);
  let cursor = 0;
  for (const seg of segments) {
    const len = segmentLength(seg);
    const end = cursor + len;
    if (seg.kind === "text" && at >= cursor && at <= end) {
      return { text: seg.text, caret: at - cursor, segmentStart: cursor };
    }
    cursor = end;
  }
  return { text: "", caret: 0, segmentStart: at };
}

export function applyDictationToDoc(
  doc: ComposerDocument,
  nextText: string,
  previousText: string,
): ComposerDocument | null {
  const end = docLength(doc.segments);
  if (nextText === previousText) return doc;
  if (nextText.startsWith(previousText)) {
    const delta = nextText.slice(previousText.length);
    return replaceRangeAtomic(doc, end, end, delta);
  }
  if (previousText.startsWith(nextText)) {
    const removeLen = previousText.length - nextText.length;
    const last = doc.segments[doc.segments.length - 1];
    if (last && last.kind === "text" && last.text.length >= removeLen) {
      return replaceRangeAtomic(doc, end - removeLen, end, "");
    }
    return null;
  }
  return null;
}

export function createDocHistory(): ComposerDocHistory {
  return { undo: [], redo: [] };
}

const MAX_HISTORY_DEPTH = 100;

export function pushDocHistory(
  history: ComposerDocHistory,
  snapshot: ComposerDocument,
): ComposerDocHistory {
  const nextUndo = [...history.undo, snapshot];
  if (nextUndo.length > MAX_HISTORY_DEPTH) {
    nextUndo.shift();
  }
  return { undo: nextUndo, redo: [] };
}

export function undoDocHistory(
  history: ComposerDocHistory,
  current: ComposerDocument,
): { history: ComposerDocHistory; doc: ComposerDocument } | null {
  if (history.undo.length === 0) return null;
  const previous = history.undo[history.undo.length - 1];
  if (!previous) return null;
  return {
    history: {
      undo: history.undo.slice(0, -1),
      redo: [...history.redo, current],
    },
    doc: previous,
  };
}

export function redoDocHistory(
  history: ComposerDocHistory,
  current: ComposerDocument,
): { history: ComposerDocHistory; doc: ComposerDocument } | null {
  if (history.redo.length === 0) return null;
  const next = history.redo[history.redo.length - 1];
  if (!next) return null;
  return {
    history: {
      undo: [...history.undo, current],
      redo: history.redo.slice(0, -1),
    },
    doc: next,
  };
}

export function isStrictlyEmptyDoc(doc: ComposerDocument, pendingCount = 0): boolean {
  return (
    docLength(doc.segments) === 0 &&
    doc.attachments.length === 0 &&
    doc.selection.anchor === doc.selection.focus &&
    pendingCount === 0
  );
}

export function isBijectionValid(doc: ComposerDocument): boolean {
  if (doc.attachments.length > MAX_ATTACHMENTS_PER_MESSAGE) return false;
  const ids = new Set<string>();
  const numberableIds = new Set<string>();
  for (const att of doc.attachments) {
    if (ids.has(att.id)) return false;
    ids.add(att.id);
    if (isNumberableImage(att)) {
      numberableIds.add(att.id);
    }
  }
  const chipCounts = new Map<string, number>();
  for (const seg of doc.segments) {
    if (seg.kind === "chip") {
      if (!numberableIds.has(seg.id)) return false;
      chipCounts.set(seg.id, (chipCounts.get(seg.id) ?? 0) + 1);
    }
  }
  for (const count of chipCounts.values()) {
    if (count > 1) return false;
  }
  for (const id of numberableIds) {
    const count = chipCounts.get(id) ?? 0;
    if (count !== 1) return false;
  }
  const ranks = Array.from(imageRankMap(doc.attachments).values()).sort((a, b) => a - b);
  for (let i = 0; i < ranks.length; i += 1) {
    if (ranks[i] !== i + 1) return false;
  }
  const total = docLength(doc.segments);
  return (
    doc.selection.anchor >= 0 &&
    doc.selection.anchor <= total &&
    doc.selection.focus >= 0 &&
    doc.selection.focus <= total
  );
}
