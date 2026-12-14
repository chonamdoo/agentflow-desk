export interface A2UiFence {
  readonly index: number;
  readonly json: string;
  readonly startLine: number;
  readonly endLine: number;
}

export type A2UiSentinelKind = "express" | "direct_json";

export interface A2UiSentinelBlock {
  readonly index: number;
  readonly kind: A2UiSentinelKind;
  readonly source: string;
  readonly startOffset: number;
  readonly endOffset: number;
}

interface TextSpan {
  readonly start: number;
  readonly end: number;
}

interface LineSpan {
  readonly start: number;
  readonly contentEnd: number;
  readonly rawEnd: number;
  readonly text: string;
}

const MAX_SENTINEL_BLOCKS = 8;
const EXPRESS_OPEN_TAG = "<a2ui>";
const EXPRESS_CLOSE_TAG = "</a2ui>";
const DIRECT_JSON_OPEN_TAG = "<a2ui-json>";
const DIRECT_JSON_CLOSE_TAG = "</a2ui-json>";
const HORIZONTAL_WHITESPACE_ONLY = /^[ \t]*$/;

interface FenceOpen {
  readonly char: string;
  readonly length: number;
  readonly info: string;
}

const LEADING_WHITESPACE =
  /^[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/u;
const TRAILING_WHITESPACE =
  /[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/u;

const trimStartWhitespace = (value: string): string => value.replace(LEADING_WHITESPACE, "");
const trimWhitespace = (value: string): string =>
  trimStartWhitespace(value).replace(TRAILING_WHITESPACE, "");

function parseFenceOpen(trimmed: string): FenceOpen | null {
  const char = trimmed[0];
  if (char !== "`" && char !== "~") return null;
  let length = 0;
  while (trimmed[length] === char) length += 1;
  if (length < 3) return null;
  const info = trimmed.slice(length);
  if (char === "`" && info.includes("`")) return null;
  return { char, length, info };
}

function isFenceClose(trimmed: string, open: FenceOpen): boolean {
  let length = 0;
  while (trimmed[length] === open.char) length += 1;
  return length >= open.length && trimWhitespace(trimmed.slice(length)) === "";
}

function isTargetInfo(info: string): boolean {
  const lang = trimWhitespace(info).toLowerCase();
  return lang === "a2ui" || lang === "genui";
}

function splitTextLines(text: string): string[] {
  const lines = text.split("\n");
  const last = lines.length - 1;
  if (lines[last] === "") lines.pop();
  return lines.map((line, index) =>
    index < last && line.endsWith("\r") ? line.slice(0, -1) : line,
  );
}

function scanA2UiFences(lines: readonly string[]): A2UiFence[] {
  const fences: A2UiFence[] = [];
  let open: FenceOpen | null = null;
  let target = false;
  let startLine = 0;
  let body: string[] = [];
  for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
    const line = lines[lineIndex] ?? "";
    const trimmed = trimStartWhitespace(line);
    if (!open) {
      const next = parseFenceOpen(trimmed);
      if (next) {
        open = next;
        target = isTargetInfo(next.info);
        startLine = lineIndex;
        body = [];
      }
      continue;
    }
    if (isFenceClose(trimmed, open)) {
      if (target) {
        fences.push({
          index: fences.length,
          json: body.join("\n"),
          startLine,
          endLine: lineIndex,
        });
      }
      open = null;
      body = [];
      continue;
    }
    body.push(line);
  }
  if (open && target) {
    fences.push({
      index: fences.length,
      json: body.join("\n"),
      startLine,
      endLine: lines.length - 1,
    });
  }
  return fences;
}

export function extractA2UiFences(text: string): {
  readonly fences: readonly A2UiFence[];
  readonly textWithoutTargetFences: string;
} {
  const lines = splitTextLines(text);
  const fences = scanA2UiFences(lines);
  return { fences, textWithoutTargetFences: removeFenceLines(lines, fences, () => true) };
}

function removeFenceLines(
  lines: readonly string[],
  fences: readonly A2UiFence[],
  shouldRemove: (fence: A2UiFence) => boolean,
): string {
  const dropped = new Set<number>();
  for (const fence of fences) {
    if (!shouldRemove(fence)) continue;
    for (let line = fence.startLine; line <= fence.endLine; line += 1) dropped.add(line);
  }
  return lines.filter((_, index) => !dropped.has(index)).join("\n");
}

function splitTextLineSpans(text: string): LineSpan[] {
  const spans: LineSpan[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    const nl = text.indexOf("\n", cursor);
    if (nl === -1) {
      spans.push({
        start: cursor,
        contentEnd: text.length,
        rawEnd: text.length,
        text: text.slice(cursor),
      });
      break;
    }
    const contentEnd = nl > cursor && text[nl - 1] === "\r" ? nl - 1 : nl;
    spans.push({
      start: cursor,
      contentEnd,
      rawEnd: nl + 1,
      text: text.slice(cursor, contentEnd),
    });
    cursor = nl + 1;
  }
  return spans;
}

function collectMarkdownFenceSpans(text: string): TextSpan[] {
  const spans: TextSpan[] = [];
  let open: { readonly fence: FenceOpen; readonly start: number } | null = null;
  let cursor = 0;
  while (cursor < text.length) {
    const nl = text.indexOf("\n", cursor);
    const rawEnd = nl === -1 ? text.length : nl + 1;
    const contentEnd = nl === -1 ? text.length : nl > cursor && text[nl - 1] === "\r" ? nl - 1 : nl;
    const trimmed = trimStartWhitespace(text.slice(cursor, contentEnd));
    if (!open) {
      const next = parseFenceOpen(trimmed);
      if (next) open = { fence: next, start: cursor };
    } else if (isFenceClose(trimmed, open.fence)) {
      spans.push({ start: open.start, end: rawEnd });
      open = null;
    }
    cursor = rawEnd;
  }
  if (open) {
    spans.push({ start: open.start, end: text.length });
  }
  return spans;
}

function enclosingFenceEnd(pos: number, fenceSpans: readonly TextSpan[]): number | null {
  for (const span of fenceSpans) {
    if (pos >= span.start && pos < span.end) return span.end;
  }
  return null;
}

export function scanA2UiSentinelBlocks(
  text: string,
  legacyFenceCount: number,
): A2UiSentinelBlock[] {
  if (!text.includes(EXPRESS_OPEN_TAG) && !text.includes(DIRECT_JSON_OPEN_TAG)) {
    return [];
  }
  const fenceSpans = collectMarkdownFenceSpans(text);
  const blocks: A2UiSentinelBlock[] = [];
  let cursor = 0;

  while (cursor < text.length) {
    const nextExpress = text.indexOf(EXPRESS_OPEN_TAG, cursor);
    const nextDirect = text.indexOf(DIRECT_JSON_OPEN_TAG, cursor);
    let tagStart = -1;
    let kind: A2UiSentinelKind = "express";
    if (nextExpress !== -1 && (nextDirect === -1 || nextExpress <= nextDirect)) {
      tagStart = nextExpress;
      kind = "express";
    } else if (nextDirect !== -1) {
      tagStart = nextDirect;
      kind = "direct_json";
    } else {
      break;
    }

    const fenceEnd = enclosingFenceEnd(tagStart, fenceSpans);
    if (fenceEnd !== null) {
      cursor = fenceEnd;
      continue;
    }

    const openTag = kind === "express" ? EXPRESS_OPEN_TAG : DIRECT_JSON_OPEN_TAG;
    const closeTag = kind === "express" ? EXPRESS_CLOSE_TAG : DIRECT_JSON_CLOSE_TAG;
    const bodyStart = tagStart + openTag.length;
    const bodyEnd = text.indexOf(closeTag, bodyStart);
    if (bodyEnd === -1) {
      return [];
    }
    if (blocks.length >= MAX_SENTINEL_BLOCKS) {
      return [];
    }
    const tagEnd = bodyEnd + closeTag.length;
    blocks.push({
      index: legacyFenceCount + blocks.length,
      kind,
      source: text.slice(bodyStart, bodyEnd),
      startOffset: tagStart,
      endOffset: tagEnd,
    });
    cursor = tagEnd;
  }

  return blocks;
}

function findLineIndexForOffset(lineSpans: readonly LineSpan[], offset: number): number {
  let low = 0;
  let high = lineSpans.length - 1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    const span = lineSpans[mid];
    if (!span) break;
    if (offset < span.start) {
      high = mid - 1;
    } else if (offset >= span.rawEnd) {
      low = mid + 1;
    } else {
      return mid;
    }
  }
  return Math.max(0, Math.min(lineSpans.length - 1, low));
}

export function stripA2UiFencesByIndex(text: string, indexes: ReadonlySet<number>): string {
  if (indexes.size === 0) return text;
  const lines = splitTextLines(text);
  const fences = scanA2UiFences(lines);

  let needsSentinels = false;
  for (const idx of indexes) {
    if (idx >= fences.length) {
      needsSentinels = true;
      break;
    }
  }
  if (!needsSentinels) {
    return removeFenceLines(lines, fences, (fence) => indexes.has(fence.index));
  }

  const selectedSentinels = scanA2UiSentinelBlocks(text, fences.length).filter((block) =>
    indexes.has(block.index),
  );
  if (selectedSentinels.length === 0) {
    return removeFenceLines(lines, fences, (fence) => indexes.has(fence.index));
  }

  const lineSpans = splitTextLineSpans(text);
  const droppedLines = new Set<number>();
  for (const fence of fences) {
    if (!indexes.has(fence.index)) continue;
    for (let line = fence.startLine; line <= fence.endLine; line += 1) droppedLines.add(line);
  }

  const inlineCuts: TextSpan[] = [];
  for (const sentinel of selectedSentinels) {
    const openLineIdx = findLineIndexForOffset(lineSpans, sentinel.startOffset);
    const closeLineIdx = findLineIndexForOffset(
      lineSpans,
      Math.max(sentinel.startOffset, sentinel.endOffset - 1),
    );
    const openSpan = lineSpans[openLineIdx];
    const closeSpan = lineSpans[closeLineIdx];
    const beforeOnOpen = openSpan ? text.slice(openSpan.start, sentinel.startOffset) : "";
    const afterOnClose = closeSpan ? text.slice(sentinel.endOffset, closeSpan.contentEnd) : "";
    if (
      openSpan &&
      closeSpan &&
      HORIZONTAL_WHITESPACE_ONLY.test(beforeOnOpen) &&
      HORIZONTAL_WHITESPACE_ONLY.test(afterOnClose)
    ) {
      for (let line = openLineIdx; line <= closeLineIdx; line += 1) droppedLines.add(line);
    } else {
      inlineCuts.push({ start: sentinel.startOffset, end: sentinel.endOffset });
    }
  }

  if (inlineCuts.length === 0) {
    return lines.filter((_, index) => !droppedLines.has(index)).join("\n");
  }

  inlineCuts.sort((a, b) => a.start - b.start);
  const keptLines: string[] = [];
  let cutIdx = 0;
  let lineIdx = 0;

  while (lineIdx < lineSpans.length) {
    if (droppedLines.has(lineIdx)) {
      lineIdx += 1;
      continue;
    }
    let span = lineSpans[lineIdx];
    if (!span) break;
    let piece = "";
    let pos = span.start;
    let currentLineIdx = lineIdx;

    while (true) {
      while (cutIdx < inlineCuts.length && (inlineCuts[cutIdx]?.end ?? 0) <= pos) {
        cutIdx += 1;
      }
      const cut = inlineCuts[cutIdx];
      if (!cut || cut.start >= span.contentEnd) {
        piece += text.slice(pos, span.contentEnd);
        break;
      }
      if (cut.start > pos) {
        piece += text.slice(pos, cut.start);
      }
      pos = cut.end;
      cutIdx += 1;
      if (pos > span.contentEnd) {
        const endLineIdx = findLineIndexForOffset(lineSpans, Math.max(cut.start, pos - 1));
        const endSpan = lineSpans[endLineIdx];
        if (!endSpan) {
          currentLineIdx = lineSpans.length - 1;
          break;
        }
        currentLineIdx = endLineIdx;
        span = endSpan;
      }
    }

    keptLines.push(piece);
    lineIdx = currentLineIdx + 1;
  }

  return keptLines.join("\n");
}
