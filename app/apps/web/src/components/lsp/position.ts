const encoder = new TextEncoder();

function utf8Length(codePoint: number): number {
  if (codePoint < 0x80) return 1;
  if (codePoint < 0x800) return 2;
  if (codePoint < 0x10000) return 3;
  return 4;
}

export function lineTextAt(content: string, line: number): string {
  return content.split(/\r?\n/)[line] ?? "";
}

export function codePointColumnToUtf8(lineText: string, codePointColumn: number): number {
  let bytes = 0;
  let index = 0;
  for (const ch of lineText) {
    if (index >= codePointColumn) return bytes;
    bytes += utf8Length(ch.codePointAt(0) ?? 0);
    index += 1;
  }
  return encoder.encode(lineText).length;
}

export function utf8ColumnToCodePoint(lineText: string, byteColumn: number): number {
  let bytes = 0;
  let index = 0;
  for (const ch of lineText) {
    const next = bytes + utf8Length(ch.codePointAt(0) ?? 0);
    if (next > byteColumn) return index;
    bytes = next;
    index += 1;
  }
  return index;
}
