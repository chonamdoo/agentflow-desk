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

const MAX_CHART_TEXT_CHARS = 1024 * 1024;
const MAX_SVG_MARKUP_CHARS = 512 * 1024;
const MAX_NOTEBOOK_TEXT_CHARS = 2 * 1024 * 1024;
const NOTEBOOK_MAX_CELLS = 200;
const NOTEBOOK_MAX_OUTPUTS_PER_CELL = 20;
const NOTEBOOK_MAX_TEXT_BUDGET = 250_000;
const NOTEBOOK_MAX_IMAGE_BASE64_CHARS = 512_000;
const CHART_MAX_SERIES = 32;
const CHART_MAX_KPIS = 8;
const CHART_MAX_BREAKDOWN = 16;

export function isNotebookPath(path: string | null | undefined): boolean {
  return Boolean(path && /\.ipynb$/i.test(path.trim()));
}

export function isTsvFile(mimeType: string, path?: string | null): boolean {
  const normalizedMime = mimeType.split(";")[0]?.trim().toLowerCase() ?? "";
  if (normalizedMime === "text/tab-separated-values") return true;
  return Boolean(path && /\.tsv$/i.test(path.trim()));
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function boundedString(value: unknown, maxLen: number): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > maxLen) return null;
  return trimmed;
}

function finiteNumber(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  return value;
}

function clampPct(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(100, value));
}

export interface SafeChartKpi {
  readonly label: string;
  readonly value: number;
  readonly unit: string;
  readonly note: string | null;
}

export interface SafeChartSeriesItem {
  readonly label: string;
  readonly value: number;
  readonly sharePct: number | null;
  readonly pctOfMax: number;
  readonly details: readonly string[];
}

export interface SafeChartBreakdownItem {
  readonly label: string;
  readonly value: number;
  readonly sharePct: number;
}

export interface SafeChartDocument {
  readonly schema: string;
  readonly title: string;
  readonly asOf: string | null;
  readonly unit: string;
  readonly kpis: readonly SafeChartKpi[];
  readonly series: readonly SafeChartSeriesItem[];
  readonly breakdown: readonly SafeChartBreakdownItem[];
}

export type SafeChartParseResult =
  | { readonly ok: true; readonly chart: SafeChartDocument }
  | { readonly ok: false; readonly reason: "empty" | "not_chart" | "invalid" | "limit_exceeded" };

const CHART_SCHEMAS = new Set(["nara.report.v1", "afdesk.chart/1", "report.v1"]);

export function parseSafeChartDocument(raw: string): SafeChartParseResult {
  if (!raw.trim()) return { ok: false, reason: "empty" };
  if (raw.length > MAX_CHART_TEXT_CHARS) return { ok: false, reason: "limit_exceeded" };

  const analyzed = analyzeJsonText(raw);
  if (!analyzed.ok) {
    return {
      ok: false,
      reason: analyzed.reason === "limit_exceeded" ? "limit_exceeded" : "invalid",
    };
  }
  if (!isPlainRecord(analyzed.value)) {
    return { ok: false, reason: "not_chart" };
  }

  const root = analyzed.value;
  const schema = typeof root.schema === "string" ? root.schema.trim() : "";
  if (!CHART_SCHEMAS.has(schema)) {
    return { ok: false, reason: "not_chart" };
  }

  const title = boundedString(root.title, 160);
  if (!title) return { ok: false, reason: "invalid" };
  const asOf = boundedString(root.asOf, 60);
  const unit = boundedString(root.unit, 24) ?? "";

  const kpis: SafeChartKpi[] = [];
  if (root.kpis !== undefined) {
    if (!Array.isArray(root.kpis) || root.kpis.length > CHART_MAX_KPIS) {
      return { ok: false, reason: "invalid" };
    }
    for (const item of root.kpis) {
      if (!isPlainRecord(item)) return { ok: false, reason: "invalid" };
      const label = boundedString(item.label, 60);
      const value = finiteNumber(item.value);
      if (!label || value === null) return { ok: false, reason: "invalid" };
      const kpiUnit = boundedString(item.unit, 24) ?? "";
      const note =
        boundedString(item.delta, 60) ??
        boundedString(item.baseline, 60) ??
        boundedString(item.note, 80);
      kpis.push({ label, value, unit: kpiUnit, note });
    }
  }

  const rawSeries = root.channels ?? root.series ?? root.items;
  const seriesTemp: Array<{
    label: string;
    value: number;
    sharePct: number | null;
    details: string[];
  }> = [];
  if (rawSeries !== undefined) {
    if (!Array.isArray(rawSeries) || rawSeries.length > CHART_MAX_SERIES) {
      return { ok: false, reason: "invalid" };
    }
    for (const entry of rawSeries) {
      if (!isPlainRecord(entry)) return { ok: false, reason: "invalid" };
      const label = boundedString(entry.name, 80) ?? boundedString(entry.label, 80);
      const value =
        finiteNumber(entry.applications) ??
        finiteNumber(entry.value) ??
        finiteNumber(entry.count) ??
        finiteNumber(entry.copies);
      if (!label || value === null || value < 0) return { ok: false, reason: "invalid" };
      const sharePctRaw = finiteNumber(entry.sharePct);
      const sharePct = sharePctRaw !== null ? clampPct(sharePctRaw) : null;
      const details: string[] = [];
      const copies = finiteNumber(entry.copies);
      if (copies !== null && copies !== value) details.push(`부수 ${copies}`);
      const approved = finiteNumber(entry.approved);
      if (approved !== null) details.push(`확정 ${approved}`);
      const canceled = finiteNumber(entry.canceled);
      if (canceled !== null) details.push(`취소 ${canceled}`);
      const note = boundedString(entry.note, 80);
      if (note) details.push(note);
      seriesTemp.push({ label, value, sharePct, details });
    }
  }
  const maxSeriesValue = seriesTemp.reduce((max, item) => Math.max(max, item.value), 0);
  const series: SafeChartSeriesItem[] = seriesTemp.map((item) => ({
    label: item.label,
    value: item.value,
    sharePct: item.sharePct,
    pctOfMax: maxSeriesValue > 0 ? clampPct(Math.round((item.value / maxSeriesValue) * 100)) : 0,
    details: item.details,
  }));

  const rawBreakdown = root.posterMix ?? root.breakdown;
  const breakdownTemp: Array<{ label: string; value: number; sharePct: number | null }> = [];
  if (rawBreakdown !== undefined) {
    if (!Array.isArray(rawBreakdown) || rawBreakdown.length > CHART_MAX_BREAKDOWN) {
      return { ok: false, reason: "invalid" };
    }
    for (const entry of rawBreakdown) {
      if (!isPlainRecord(entry)) return { ok: false, reason: "invalid" };
      const label = boundedString(entry.name, 80) ?? boundedString(entry.label, 80);
      const value =
        finiteNumber(entry.copies) ?? finiteNumber(entry.value) ?? finiteNumber(entry.count);
      if (!label || value === null || value < 0) return { ok: false, reason: "invalid" };
      const sharePctRaw = finiteNumber(entry.sharePct);
      breakdownTemp.push({
        label,
        value,
        sharePct: sharePctRaw !== null ? clampPct(sharePctRaw) : null,
      });
    }
  }
  const breakdownTotal = breakdownTemp.reduce((sum, item) => sum + item.value, 0);
  const breakdown: SafeChartBreakdownItem[] = breakdownTemp.map((item) => ({
    label: item.label,
    value: item.value,
    sharePct:
      item.sharePct ??
      (breakdownTotal > 0 ? clampPct(Number(((item.value / breakdownTotal) * 100).toFixed(1))) : 0),
  }));

  if (kpis.length === 0 && series.length === 0 && breakdown.length === 0) {
    return { ok: false, reason: "invalid" };
  }

  return {
    ok: true,
    chart: { schema, title, asOf, unit, kpis, series, breakdown },
  };
}

const SVG_NS = "http://www.w3.org/2000/svg";
const ALLOWED_SVG_TAGS = new Set([
  "svg",
  "g",
  "defs",
  "title",
  "desc",
  "rect",
  "circle",
  "ellipse",
  "line",
  "polyline",
  "polygon",
  "path",
  "text",
  "tspan",
  "lineargradient",
  "radialgradient",
  "stop",
  "clippath",
  "mask",
]);
const DRAWABLE_SVG_TAGS = new Set([
  "rect",
  "circle",
  "ellipse",
  "line",
  "polyline",
  "polygon",
  "path",
  "text",
  "tspan",
]);
const ALLOWED_SVG_ATTRS = new Set([
  "id",
  "viewbox",
  "width",
  "height",
  "x",
  "y",
  "x1",
  "y1",
  "x2",
  "y2",
  "cx",
  "cy",
  "r",
  "rx",
  "ry",
  "d",
  "points",
  "fill",
  "fill-opacity",
  "fill-rule",
  "stroke",
  "stroke-width",
  "stroke-opacity",
  "stroke-linecap",
  "stroke-linejoin",
  "stroke-dasharray",
  "stroke-dashoffset",
  "opacity",
  "transform",
  "font-family",
  "font-size",
  "font-weight",
  "letter-spacing",
  "text-anchor",
  "dominant-baseline",
  "dx",
  "dy",
  "offset",
  "stop-color",
  "stop-opacity",
  "gradientunits",
  "gradienttransform",
  "clip-path",
  "mask",
  "preserveaspectratio",
  "role",
  "aria-label",
]);
const INTERNAL_URL_REF_RE = /^url\(#([A-Za-z_][A-Za-z0-9_-]{0,63})\)$/;
const FORBIDDEN_SVG_VALUE_RE =
  /(?:javascript:|vbscript:|data:|https?:|\/\/|expression\s*\(|@import)/i;
const SVG_MAX_NODES = 4000;

function isSafeSvgAttrValue(attrName: string, rawValue: string): boolean {
  const value = rawValue.trim();
  if (value.length > 8192) return false;
  if (FORBIDDEN_SVG_VALUE_RE.test(value)) return false;
  if (/url\s*\(/i.test(value)) {
    if (
      attrName !== "fill" &&
      attrName !== "stroke" &&
      attrName !== "clip-path" &&
      attrName !== "mask"
    ) {
      return false;
    }
    return INTERNAL_URL_REF_RE.test(value);
  }
  return true;
}

export type SafeSvgSanitizeResult =
  | { readonly ok: true; readonly svg: string }
  | { readonly ok: false; readonly reason: "empty" | "invalid" | "too_large" };

export function sanitizeSafeSvgMarkup(raw: string): SafeSvgSanitizeResult {
  const trimmed = raw.trim();
  if (!trimmed) return { ok: false, reason: "empty" };
  if (trimmed.length > MAX_SVG_MARKUP_CHARS) return { ok: false, reason: "too_large" };
  if (typeof DOMParser === "undefined" || typeof XMLSerializer === "undefined") {
    return { ok: false, reason: "invalid" };
  }

  const parsed = new DOMParser().parseFromString(trimmed, "image/svg+xml");
  if (parsed.getElementsByTagName("parsererror").length > 0) {
    return { ok: false, reason: "invalid" };
  }
  const root = parsed.documentElement;
  if (root?.localName.toLowerCase() !== "svg") {
    return { ok: false, reason: "invalid" };
  }

  const cleanDoc = document.implementation.createDocument(SVG_NS, "svg", null);
  const cleanRoot = cleanDoc.documentElement;
  let nodeCount = 0;
  let drawableCount = 0;

  const copyAttrs = (src: Element, dst: Element) => {
    for (const attr of Array.from(src.attributes)) {
      const lower = attr.name.toLowerCase();
      if (lower === "xmlns" || lower.startsWith("xmlns:")) continue;
      if (lower.startsWith("on")) continue;
      if (!ALLOWED_SVG_ATTRS.has(lower)) continue;
      if (!isSafeSvgAttrValue(lower, attr.value)) continue;
      dst.setAttribute(attr.name, attr.value);
    }
  };

  const walk = (src: Element, dst: Element): boolean => {
    for (const child of Array.from(src.childNodes)) {
      nodeCount += 1;
      if (nodeCount > SVG_MAX_NODES) return false;
      if (child.nodeType === Node.TEXT_NODE) {
        const tag = src.localName.toLowerCase();
        if (tag === "text" || tag === "tspan" || tag === "title" || tag === "desc") {
          dst.appendChild(cleanDoc.createTextNode(child.textContent ?? ""));
        }
        continue;
      }
      if (child.nodeType !== Node.ELEMENT_NODE) continue;
      const el = child as Element;
      const lowerTag = el.localName.toLowerCase();
      if (!ALLOWED_SVG_TAGS.has(lowerTag) || lowerTag === "svg") continue;
      if (DRAWABLE_SVG_TAGS.has(lowerTag)) drawableCount += 1;
      const next = cleanDoc.createElementNS(SVG_NS, el.localName);
      copyAttrs(el, next);
      if (!walk(el, next)) return false;
      dst.appendChild(next);
    }
    return true;
  };

  copyAttrs(root, cleanRoot);
  if (!walk(root, cleanRoot)) return { ok: false, reason: "too_large" };
  if (drawableCount === 0) return { ok: false, reason: "empty" };
  if (!cleanRoot.getAttribute("xmlns")) {
    cleanRoot.setAttribute("xmlns", SVG_NS);
  }
  const serialized = new XMLSerializer().serializeToString(cleanRoot);
  return { ok: true, svg: serialized };
}

const ANSI_ESCAPE_RE = new RegExp(`${String.fromCharCode(0x1b)}\\[[0-9;?]*[ -/]*[@-~]`, "g");
const BASE64_CLEAN_RE = /^[A-Za-z0-9+/]+=*$/;
const ACTIVE_NOTEBOOK_MIMES = [
  "text/html",
  "application/javascript",
  "text/javascript",
  "application/vnd.jupyter.widget-view+json",
] as const;

function stripAnsi(input: string): string {
  return input.replace(ANSI_ESCAPE_RE, "");
}

function joinNotebookLines(raw: unknown): string {
  if (typeof raw === "string") return raw;
  if (Array.isArray(raw)) {
    const parts: string[] = [];
    for (const part of raw) {
      if (typeof part === "string") parts.push(part);
    }
    return parts.join("");
  }
  return "";
}

function decodeBase64Prefix(b64: string, maxBytes: number): Uint8Array | null {
  const clean = b64.replace(/\s+/g, "");
  if (!clean || clean.length > NOTEBOOK_MAX_IMAGE_BASE64_CHARS || clean.length % 4 !== 0) {
    return null;
  }
  if (!BASE64_CLEAN_RE.test(clean)) return null;
  const prefixChars = Math.min(clean.length, Math.ceil((maxBytes * 4) / 3 / 4) * 4);
  try {
    const binary = atob(clean.slice(0, prefixChars));
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
      out[i] = binary.charCodeAt(i);
    }
    return out;
  } catch {
    return null;
  }
}

function matchesRasterMagic(mime: string, head: Uint8Array): boolean {
  if (mime === "image/png") {
    return (
      head.length >= 8 &&
      head[0] === 0x89 &&
      head[1] === 0x50 &&
      head[2] === 0x4e &&
      head[3] === 0x47 &&
      head[4] === 0x0d &&
      head[5] === 0x0a &&
      head[6] === 0x1a &&
      head[7] === 0x0a
    );
  }
  if (mime === "image/jpeg") {
    return head.length >= 3 && head[0] === 0xff && head[1] === 0xd8 && head[2] === 0xff;
  }
  if (mime === "image/gif") {
    return (
      head.length >= 6 &&
      head[0] === 0x47 &&
      head[1] === 0x49 &&
      head[2] === 0x46 &&
      head[3] === 0x38 &&
      (head[4] === 0x37 || head[4] === 0x39) &&
      head[5] === 0x61
    );
  }
  if (mime === "image/webp") {
    return (
      head.length >= 12 &&
      head[0] === 0x52 &&
      head[1] === 0x49 &&
      head[2] === 0x46 &&
      head[3] === 0x46 &&
      head[8] === 0x57 &&
      head[9] === 0x45 &&
      head[10] === 0x42 &&
      head[11] === 0x50
    );
  }
  return false;
}

export type SafeNotebookOutput =
  | { readonly kind: "stream"; readonly name: "stdout" | "stderr"; readonly text: string }
  | { readonly kind: "text"; readonly text: string }
  | {
      readonly kind: "error";
      readonly ename: string;
      readonly evalue: string;
      readonly traceback: string;
    }
  | { readonly kind: "image"; readonly mimeType: string; readonly dataUrl: string }
  | { readonly kind: "svg"; readonly dataUrl: string };

export type SafeNotebookCell =
  | { readonly cellType: "markdown"; readonly source: string }
  | { readonly cellType: "raw"; readonly source: string }
  | {
      readonly cellType: "code";
      readonly executionCount: number | null;
      readonly source: string;
      readonly outputs: readonly SafeNotebookOutput[];
    };

export interface SafeNotebookDocument {
  readonly language: string;
  readonly cells: readonly SafeNotebookCell[];
  readonly strippedActiveOutputCount: number;
  readonly truncated: boolean;
}

export type SafeNotebookParseResult =
  | { readonly ok: true; readonly notebook: SafeNotebookDocument }
  | { readonly ok: false; readonly reason: "empty" | "invalid" | "limit_exceeded" };

export function parseSafeNotebook(raw: string): SafeNotebookParseResult {
  if (!raw.trim()) return { ok: false, reason: "empty" };
  if (raw.length > MAX_NOTEBOOK_TEXT_CHARS) return { ok: false, reason: "limit_exceeded" };

  const analyzed = analyzeJsonText(raw);
  if (!analyzed.ok) {
    return {
      ok: false,
      reason: analyzed.reason === "limit_exceeded" ? "limit_exceeded" : "invalid",
    };
  }
  if (!isPlainRecord(analyzed.value)) return { ok: false, reason: "invalid" };

  const root = analyzed.value;
  if (root.nbformat !== 4 || !Array.isArray(root.cells)) {
    return { ok: false, reason: "invalid" };
  }
  if (root.cells.length === 0) return { ok: false, reason: "empty" };
  if (root.cells.length > NOTEBOOK_MAX_CELLS) return { ok: false, reason: "limit_exceeded" };

  const metadata = isPlainRecord(root.metadata) ? root.metadata : null;
  const langInfo =
    metadata && isPlainRecord(metadata.language_info) ? metadata.language_info : null;
  const language = boundedString(langInfo?.name, 40) ?? "code";

  let textBudget = NOTEBOOK_MAX_TEXT_BUDGET;
  let strippedActiveOutputCount = 0;
  let truncated = false;

  const consumeText = (value: string): string => {
    if (textBudget <= 0) {
      truncated = true;
      return "";
    }
    if (value.length <= textBudget) {
      textBudget -= value.length;
      return value;
    }
    truncated = true;
    const slice = value.slice(0, textBudget);
    textBudget = 0;
    return slice;
  };

  const cells: SafeNotebookCell[] = [];
  for (const rawCell of root.cells) {
    if (!isPlainRecord(rawCell)) return { ok: false, reason: "invalid" };
    const cellType = rawCell.cell_type;
    const source = consumeText(joinNotebookLines(rawCell.source));
    if (cellType === "markdown") {
      cells.push({ cellType: "markdown", source });
      continue;
    }
    if (cellType === "raw") {
      cells.push({ cellType: "raw", source });
      continue;
    }
    if (cellType !== "code") {
      cells.push({ cellType: "raw", source });
      continue;
    }

    const executionCount =
      typeof rawCell.execution_count === "number" && Number.isInteger(rawCell.execution_count)
        ? rawCell.execution_count
        : null;
    const outputs: SafeNotebookOutput[] = [];
    const rawOutputs = Array.isArray(rawCell.outputs) ? rawCell.outputs : [];
    if (rawOutputs.length > NOTEBOOK_MAX_OUTPUTS_PER_CELL) {
      truncated = true;
    }
    for (const rawOut of rawOutputs.slice(0, NOTEBOOK_MAX_OUTPUTS_PER_CELL)) {
      if (!isPlainRecord(rawOut)) continue;
      const outType = rawOut.output_type;
      if (outType === "stream") {
        const streamName = rawOut.name === "stderr" ? "stderr" : "stdout";
        const text = consumeText(stripAnsi(joinNotebookLines(rawOut.text)));
        if (text) outputs.push({ kind: "stream", name: streamName, text });
        continue;
      }
      if (outType === "error") {
        const ename = boundedString(rawOut.ename, 120) ?? "Error";
        const evalue = consumeText(
          stripAnsi(typeof rawOut.evalue === "string" ? rawOut.evalue : ""),
        );
        const traceback = consumeText(stripAnsi(joinNotebookLines(rawOut.traceback)));
        outputs.push({ kind: "error", ename, evalue, traceback });
        continue;
      }
      if (outType === "display_data" || outType === "execute_result") {
        const data = isPlainRecord(rawOut.data) ? rawOut.data : null;
        if (!data) continue;
        for (const activeMime of ACTIVE_NOTEBOOK_MIMES) {
          if (data[activeMime] !== undefined) {
            strippedActiveOutputCount += 1;
          }
        }
        for (const rasterMime of ["image/png", "image/jpeg", "image/gif", "image/webp"] as const) {
          const rawImg = data[rasterMime];
          if (rawImg === undefined) continue;
          const b64 = joinNotebookLines(rawImg).replace(/\s+/g, "");
          const head = decodeBase64Prefix(b64, 16);
          if (head && matchesRasterMagic(rasterMime, head)) {
            outputs.push({
              kind: "image",
              mimeType: rasterMime,
              dataUrl: `data:${rasterMime};base64,${b64}`,
            });
          } else {
            strippedActiveOutputCount += 1;
          }
        }
        if (data["image/svg+xml"] !== undefined) {
          const svgRaw = joinNotebookLines(data["image/svg+xml"]);
          const clean = sanitizeSafeSvgMarkup(svgRaw);
          if (clean.ok) {
            outputs.push({ kind: "svg", dataUrl: buildSafeSvgDataUrl(clean.svg) });
          } else {
            strippedActiveOutputCount += 1;
          }
        }
        if (data["text/plain"] !== undefined) {
          const text = consumeText(stripAnsi(joinNotebookLines(data["text/plain"])));
          if (text) outputs.push({ kind: "text", text });
        }
      }
    }

    cells.push({
      cellType: "code",
      executionCount,
      source,
      outputs,
    });
  }

  return {
    ok: true,
    notebook: {
      language,
      cells,
      strippedActiveOutputCount,
      truncated,
    },
  };
}
