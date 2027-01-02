const EXTENDED_PICTOGRAPHIC_RE = /\p{Extended_Pictographic}/u;

function isBidiOrInvisibleControlCodePoint(cp: number): boolean {
  return (
    cp === 0x061c ||
    (cp >= 0x200b && cp <= 0x200f) ||
    (cp >= 0x2028 && cp <= 0x202e) ||
    cp === 0x2060 ||
    (cp >= 0x2066 && cp <= 0x2069) ||
    cp === 0xfeff ||
    (cp >= 0xe0000 && cp <= 0xe007f)
  );
}

function isEmojiModifierOrVariant(cp: number): boolean {
  return cp === 0xfe0f || (cp >= 0x1f3fb && cp <= 0x1f3ff);
}

function isEmojiChar(ch: string): boolean {
  return EXTENDED_PICTOGRAPHIC_RE.test(ch);
}

function isEmojiZwjInContext(chars: readonly string[], index: number): boolean {
  let prev = index - 1;
  while (prev >= 0) {
    const ch = chars[prev];
    const cp = ch?.codePointAt(0);
    if (cp !== undefined && isEmojiModifierOrVariant(cp)) {
      prev -= 1;
      continue;
    }
    break;
  }
  const prevChar = prev >= 0 ? chars[prev] : undefined;
  const nextChar = index + 1 < chars.length ? chars[index + 1] : undefined;
  return Boolean(prevChar && nextChar && isEmojiChar(prevChar) && isEmojiChar(nextChar));
}

function formatCodePointMarker(cp: number): string {
  return `<U+${cp.toString(16).toUpperCase().padStart(4, "0")}>`;
}

interface InvisibleCharsVisualization {
  readonly display: string;
  readonly count: number;
  readonly hasInvisible: boolean;
}

function visualizeInvisibleChars(text: string): InvisibleCharsVisualization {
  const chars = Array.from(text);
  let count = 0;
  let changed = false;
  const out: string[] = [];
  for (let i = 0; i < chars.length; i += 1) {
    const ch = chars[i] ?? "";
    const cp = ch.codePointAt(0);
    if (cp !== undefined && isBidiOrInvisibleControlCodePoint(cp)) {
      if (cp === 0x200d && isEmojiZwjInContext(chars, i)) {
        out.push(ch);
        continue;
      }
      count += 1;
      changed = true;
      out.push(formatCodePointMarker(cp));
    } else {
      out.push(ch);
    }
  }
  return {
    display: changed ? out.join("") : text,
    count,
    hasInvisible: count > 0,
  };
}

export function formatVisibleApprovalText(text: string): string {
  return visualizeInvisibleChars(text).display;
}

export function countInvisibleControlChars(values: readonly (string | null | undefined)[]): number {
  let total = 0;
  for (const val of values) {
    if (val) {
      total += visualizeInvisibleChars(val).count;
    }
  }
  return total;
}
