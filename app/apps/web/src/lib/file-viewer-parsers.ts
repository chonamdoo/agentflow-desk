export const STRUCTURED_MAX_DEPTH = 64;
export const STRUCTURED_MAX_ROWS = 10_000;
export const STRUCTURED_MAX_COLS = 200;
const STRUCTURED_MAX_CELLS = 100_000;

export function middleTruncateFilename(name: string, maxChars = 28): string {
  if (name.length <= maxChars || maxChars < 8) return name;
  const dotIdx = name.lastIndexOf(".");
  const hasExt = dotIdx > 0 && dotIdx < name.length - 1 && name.length - dotIdx <= 10;
  const ext = hasExt ? name.slice(dotIdx) : "";
  const stem = hasExt ? name.slice(0, dotIdx) : name;
  const budget = maxChars - ext.length - 1;
  if (budget <= 3) return name.slice(0, maxChars - 1) + "…";
  const head = Math.ceil(budget * 0.6);
  const tail = Math.max(1, budget - head);
  return `${stem.slice(0, head)}…${stem.slice(stem.length - tail)}${ext}`;
}

export function buildSandboxedHtmlSrcDoc(
  sanitizedHtml: string,
  theme: "light" | "dark" = "light",
): string {
  const csp =
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; connect-src 'none'; object-src 'none'; frame-src 'none'";
  const baseStyle =
    `:root{color-scheme:${theme};background:Canvas;color:CanvasText;}` +
    `body{margin:16px;font-family:-apple-system,system-ui,sans-serif;line-height:1.6;word-break:break-word;background:Canvas;color:CanvasText;}` +
    "a{color:LinkText;}" +
    "table{border-collapse:collapse;max-width:100%;}" +
    "th,td{border:1px solid currentColor;padding:6px 10px;text-align:left;}" +
    "img{max-width:100%;height:auto;}" +
    "pre,code{font-family:ui-monospace,Menlo,monospace;white-space:pre-wrap;}";
  return `<!doctype html><html><head><meta charset="utf-8"><meta name="color-scheme" content="${theme}"><meta http-equiv="Content-Security-Policy" content="${csp}"><meta name="referrer" content="no-referrer"><style>${baseStyle}</style></head><body>${sanitizedHtml}</body></html>`;
}

export function buildSafeSvgDataUrl(sanitizedSvg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(sanitizedSvg)}`;
}

export type CsvParseResult =
  | {
      readonly ok: true;
      readonly headers: readonly string[];
      readonly rows: readonly (readonly string[])[];
      readonly colCount: number;
      readonly cellCount: number;
    }
  | {
      readonly ok: false;
      readonly reason: "limit_exceeded" | "parse_error";
    };

export function parseCsvRfc4180(raw: string, delimiter = ","): CsvParseResult {
  const input = raw.startsWith("\uFEFF") ? raw.slice(1) : raw;
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let inQuotes = false;
  let i = 0;
  let colCount = 0;
  let cellCount = 0;

  const pushCell = (): boolean => {
    row.push(field);
    field = "";
    cellCount += 1;
    if (row.length > STRUCTURED_MAX_COLS || cellCount > STRUCTURED_MAX_CELLS) {
      return false;
    }
    return true;
  };

  const pushRow = (): boolean => {
    if (!pushCell()) return false;
    if (row.length > colCount) colCount = row.length;
    rows.push(row);
    row = [];
    if (rows.length > STRUCTURED_MAX_ROWS + 1) return false;
    return true;
  };

  while (i < input.length) {
    const ch = input[i] ?? "";
    if (inQuotes) {
      if (ch === '"') {
        if (input[i + 1] === '"') {
          field += '"';
          i += 2;
          continue;
        }
        inQuotes = false;
        i += 1;
        continue;
      }
      if (ch === "\r" && input[i + 1] === "\n") {
        field += "\n";
        i += 2;
        continue;
      }
      field += ch;
      i += 1;
      continue;
    }
    if (ch === '"' && field.length === 0) {
      inQuotes = true;
      i += 1;
      continue;
    }
    if (ch === delimiter) {
      if (!pushCell()) return { ok: false, reason: "limit_exceeded" };
      i += 1;
      continue;
    }
    if (ch === "\r" && input[i + 1] === "\n") {
      if (!pushRow()) return { ok: false, reason: "limit_exceeded" };
      i += 2;
      continue;
    }
    if (ch === "\n" || ch === "\r") {
      if (!pushRow()) return { ok: false, reason: "limit_exceeded" };
      i += 1;
      continue;
    }
    field += ch;
    i += 1;
  }

  if (inQuotes) {
    return { ok: false, reason: "parse_error" };
  }

  if (field.length > 0 || row.length > 0) {
    if (!pushRow()) return { ok: false, reason: "limit_exceeded" };
  }

  if (rows.length === 0) {
    return { ok: true, headers: [], rows: [], colCount: 0, cellCount: 0 };
  }
  const [first, ...rest] = rows;
  return {
    ok: true,
    headers: first ?? [],
    rows: rest,
    colCount,
    cellCount,
  };
}

export type JsonAnalysisResult =
  | {
      readonly ok: true;
      readonly value: unknown;
      readonly nodeCount: number;
      readonly maxDepth: number;
      readonly tableColumns: readonly string[] | null;
      readonly tableRows: readonly Record<string, unknown>[] | null;
    }
  | {
      readonly ok: false;
      readonly reason: "limit_exceeded" | "parse_error";
    };

export function analyzeJsonText(raw: string): JsonAnalysisResult {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return { ok: false, reason: "parse_error" };
  }

  let nodeCount = 0;
  let maxDepth = 0;
  const stack: Array<{ node: unknown; depth: number }> = [{ node: value, depth: 1 }];

  while (stack.length > 0) {
    const item = stack.pop();
    if (!item) continue;
    nodeCount += 1;
    if (nodeCount > STRUCTURED_MAX_CELLS) {
      return { ok: false, reason: "limit_exceeded" };
    }
    if (item.depth > maxDepth) maxDepth = item.depth;
    if (item.depth > STRUCTURED_MAX_DEPTH) {
      return { ok: false, reason: "limit_exceeded" };
    }
    if (Array.isArray(item.node)) {
      if (item.node.length > STRUCTURED_MAX_ROWS) {
        return { ok: false, reason: "limit_exceeded" };
      }
      for (let i = 0; i < item.node.length; i++) {
        stack.push({ node: item.node[i], depth: item.depth + 1 });
      }
    } else if (item.node !== null && typeof item.node === "object") {
      const vals = Object.values(item.node as Record<string, unknown>);
      if (vals.length > STRUCTURED_MAX_COLS) {
        return { ok: false, reason: "limit_exceeded" };
      }
      for (let i = 0; i < vals.length; i++) {
        stack.push({ node: vals[i], depth: item.depth + 1 });
      }
    }
  }

  let tableColumns: string[] | null = null;
  let tableRows: Record<string, unknown>[] | null = null;
  if (
    Array.isArray(value) &&
    value.length > 0 &&
    value.length <= STRUCTURED_MAX_ROWS &&
    value.every((entry) => entry !== null && typeof entry === "object" && !Array.isArray(entry))
  ) {
    const colSet = new Set<string>();
    const rows: Record<string, unknown>[] = [];
    for (const entry of value) {
      const obj = entry as Record<string, unknown>;
      rows.push(obj);
      for (const k of Object.keys(obj)) {
        colSet.add(k);
        if (colSet.size > STRUCTURED_MAX_COLS) {
          return { ok: false, reason: "limit_exceeded" };
        }
      }
    }
    if (rows.length * colSet.size <= STRUCTURED_MAX_CELLS) {
      tableColumns = [...colSet];
      tableRows = rows;
    }
  }

  return {
    ok: true,
    value,
    nodeCount,
    maxDepth,
    tableColumns,
    tableRows,
  };
}

export function formatCellValue(value: unknown): string {
  if (value === null) return "null";
  if (value === undefined) return "";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return JSON.stringify(value);
}

function isSafeExternalHttpsUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "https:") return false;
    if (parsed.username || parsed.password) return false;
    const host = parsed.hostname.toLowerCase();
    if (
      host === "localhost" ||
      host === "127.0.0.1" ||
      host === "::1" ||
      host === "[::1]" ||
      host.endsWith(".local")
    ) {
      return false;
    }
    return true;
  } catch {
    return false;
  }
}

export type MarkdownBlock =
  | { readonly type: "heading"; readonly level: number; readonly text: string }
  | { readonly type: "paragraph"; readonly text: string }
  | { readonly type: "code"; readonly lang: string; readonly code: string }
  | { readonly type: "list"; readonly ordered: boolean; readonly items: readonly string[] }
  | { readonly type: "blockquote"; readonly text: string }
  | { readonly type: "hr" };

export function parseSafeMarkdownBlocks(raw: string): MarkdownBlock[] {
  const lines = raw.replace(/\r\n/g, "\n").split("\n");
  const blocks: MarkdownBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i] ?? "";
    const trimmed = line.trim();
    if (!trimmed) {
      i += 1;
      continue;
    }

    const fenceMatch = /^```([^\s`]*)/.exec(trimmed);
    if (fenceMatch) {
      const lang = fenceMatch[1] ?? "";
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !(lines[i] ?? "").trim().startsWith("```")) {
        codeLines.push(lines[i] ?? "");
        i += 1;
      }
      i += 1;
      blocks.push({ type: "code", lang, code: codeLines.join("\n") });
      continue;
    }

    if (/^([-*_]){3,}$/.test(trimmed)) {
      blocks.push({ type: "hr" });
      i += 1;
      continue;
    }

    const headingMatch = /^(#{1,6})\s+(.*)$/.exec(line);
    if (headingMatch) {
      blocks.push({
        type: "heading",
        level: headingMatch[1]?.length ?? 1,
        text: headingMatch[2] ?? "",
      });
      i += 1;
      continue;
    }

    if (trimmed.startsWith(">")) {
      const quoteLines: string[] = [];
      while (i < lines.length && (lines[i] ?? "").trim().startsWith(">")) {
        quoteLines.push((lines[i] ?? "").trim().replace(/^>\s?/, ""));
        i += 1;
      }
      blocks.push({ type: "blockquote", text: quoteLines.join(" ") });
      continue;
    }

    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test((lines[i] ?? "").trim())) {
        items.push((lines[i] ?? "").trim().replace(/^[-*+]\s+/, ""));
        i += 1;
      }
      blocks.push({ type: "list", ordered: false, items });
      continue;
    }

    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test((lines[i] ?? "").trim())) {
        items.push((lines[i] ?? "").trim().replace(/^\d+\.\s+/, ""));
        i += 1;
      }
      blocks.push({ type: "list", ordered: true, items });
      continue;
    }

    const paraLines: string[] = [];
    while (i < lines.length) {
      const cur = lines[i] ?? "";
      const curTrim = cur.trim();
      if (
        !curTrim ||
        /^```/.test(curTrim) ||
        /^#{1,6}\s+/.test(cur) ||
        curTrim.startsWith(">") ||
        /^[-*+]\s+/.test(curTrim) ||
        /^\d+\.\s+/.test(curTrim) ||
        /^([-*_]){3,}$/.test(curTrim)
      ) {
        break;
      }
      paraLines.push(curTrim);
      i += 1;
    }
    blocks.push({ type: "paragraph", text: paraLines.join(" ") });
  }

  return blocks;
}

export type InlineToken =
  | { readonly type: "text"; readonly value: string }
  | { readonly type: "strong"; readonly value: string }
  | { readonly type: "em"; readonly value: string }
  | { readonly type: "code"; readonly value: string }
  | { readonly type: "link"; readonly label: string; readonly href: string }
  | { readonly type: "blocked_image"; readonly alt: string };

const INLINE_PATTERN =
  /!\[([^\]]*)\]\(([^)]+)\)|\[([^\]]+)\]\(([^)]+)\)|`([^`]+)`|\*\*([^*]+)\*\*|\*([^*]+)\*/g;

export function tokenizeSafeMarkdownInline(text: string): InlineToken[] {
  const tokens: InlineToken[] = [];
  let lastIndex = 0;
  INLINE_PATTERN.lastIndex = 0;
  let match = INLINE_PATTERN.exec(text);
  while (match !== null) {
    if (match.index > lastIndex) {
      tokens.push({ type: "text", value: text.slice(lastIndex, match.index) });
    }
    if (match[1] !== undefined && match[2] !== undefined) {
      tokens.push({ type: "blocked_image", alt: match[1] });
    } else if (match[3] !== undefined && match[4] !== undefined) {
      const href = match[4].trim();
      if (isSafeExternalHttpsUrl(href)) {
        tokens.push({ type: "link", label: match[3], href });
      } else {
        tokens.push({ type: "text", value: match[3] });
      }
    } else if (match[5] !== undefined) {
      tokens.push({ type: "code", value: match[5] });
    } else if (match[6] !== undefined) {
      tokens.push({ type: "strong", value: match[6] });
    } else if (match[7] !== undefined) {
      tokens.push({ type: "em", value: match[7] });
    }
    lastIndex = INLINE_PATTERN.lastIndex;
    match = INLINE_PATTERN.exec(text);
  }
  if (lastIndex < text.length) {
    tokens.push({ type: "text", value: text.slice(lastIndex) });
  }
  return tokens;
}

export function findLineMatches(content: string, query: string): number[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return [];
  const lines = content.split("\n");
  const matches: number[] = [];
  for (let i = 0; i < lines.length; i++) {
    if ((lines[i] ?? "").toLowerCase().includes(needle)) {
      matches.push(i + 1);
    }
  }
  return matches;
}

export function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}
