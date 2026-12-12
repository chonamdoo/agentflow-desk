import { type SnippetPart, searchMatchRanges } from "@codeden/contracts";

const WIDTH = 160;

export function snippet(text: string, terms: string[]): SnippetPart[] {
  const flat = text.replace(/\s/g, " ");
  const ranges = searchMatchRanges(flat, terms);
  const first = ranges[0]?.[0] ?? 0;
  const start = Math.max(0, Math.min(first - 40, flat.length - WIDTH));
  const end = Math.min(flat.length, start + WIDTH);
  const parts: SnippetPart[] = start > 0 ? [{ text: "…", match: false }] : [];
  let at = start;
  for (const [a, b] of ranges) {
    const from = Math.max(a, start);
    const to = Math.min(b, end);
    if (from >= to) continue;
    if (from > at) parts.push({ text: flat.slice(at, from), match: false });
    parts.push({ text: flat.slice(from, to), match: true });
    at = to;
  }
  if (at < end) parts.push({ text: flat.slice(at, end), match: false });
  if (end < flat.length) parts.push({ text: "…", match: false });
  return parts;
}
