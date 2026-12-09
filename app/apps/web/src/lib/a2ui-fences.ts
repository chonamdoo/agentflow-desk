export interface A2UiFence {
  readonly index: number;
  readonly json: string;
  readonly startLine: number;
  readonly endLine: number;
}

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

export function stripA2UiFencesByIndex(text: string, indexes: ReadonlySet<number>): string {
  if (indexes.size === 0) return text;
  const lines = splitTextLines(text);
  const fences = scanA2UiFences(lines);
  return removeFenceLines(lines, fences, (fence) => indexes.has(fence.index));
}
