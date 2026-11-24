import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";

export const MAX_INLINE_TOOL_OUTPUT_BYTES = 16_384;
export const TOOL_PREVIEW_BYTES = 2_048;
export const MAX_INLINE_CSV_ROWS = 200;
export const MAX_INLINE_CSV_BYTES = 32_768;
export const MAX_DATA_QUERY_ROWS = 50;
export const MAX_DATA_QUERY_BYTES = 8_192;
export const MAX_INLINE_DOC_PAGES = 5;

const SAFE_IDENT_RE = /^[A-Za-z_][A-Za-z0-9_]{0,63}$/;
const FORBIDDEN_SQL_RE =
  /\b(?:insert|update|delete|drop|alter|create|replace|attach|detach|pragma|vacuum|reindex|begin|commit|rollback|savepoint|release|load_extension)\b/i;

export interface BlobStorePort {
  put(content: string): string;
  get(sha256: string): string | undefined;
}

export class MemoryBlobStore implements BlobStorePort {
  private readonly store = new Map<string, string>();

  put(content: string): string {
    const hash = createHash("sha256").update(content, "utf8").digest("hex");
    this.store.set(hash, content);
    return hash;
  }

  get(sha256: string): string | undefined {
    return this.store.get(sha256);
  }
}

export interface CappedToolOutput {
  truncated: boolean;
  inlineText: string;
  outputRef: string | null;
  totalBytes: number;
}

export function truncateUtf8Safe(text: string, maxBytes: number): string {
  if (Buffer.byteLength(text, "utf8") <= maxBytes) return text;
  let bytes = 0;
  let end = 0;
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i);
    if (cp === undefined) break;
    const chLen = cp > 0xffff ? 2 : 1;
    const chBytes = cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4;
    if (bytes + chBytes > maxBytes) break;
    bytes += chBytes;
    end = i + chLen;
    i += chLen;
  }
  return text.slice(0, end);
}

export function capToolOutput(
  rawOutput: string,
  blobs: BlobStorePort,
  opts: { maxInlineBytes?: number; previewBytes?: number } = {},
): CappedToolOutput {
  const maxInline = opts.maxInlineBytes ?? MAX_INLINE_TOOL_OUTPUT_BYTES;
  const previewBytes = opts.previewBytes ?? TOOL_PREVIEW_BYTES;
  const totalBytes = Buffer.byteLength(rawOutput, "utf8");
  if (totalBytes <= maxInline) {
    return { truncated: false, inlineText: rawOutput, outputRef: null, totalBytes };
  }
  const outputRef = blobs.put(rawOutput);
  const preview = truncateUtf8Safe(rawOutput, previewBytes);
  return {
    truncated: true,
    inlineText: `${preview}\n[output truncated: ${totalBytes} bytes stored at output_ref=${outputRef}]`,
    outputRef,
    totalBytes,
  };
}

export function parseCsvRows(csvText: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let inQuotes = false;
  for (let i = 0; i < csvText.length; i += 1) {
    const ch = csvText[i] as string;
    if (inQuotes) {
      if (ch === '"') {
        if (csvText[i + 1] === '"') {
          cell += '"';
          i += 1;
        } else {
          inQuotes = false;
        }
      } else {
        cell += ch;
      }
      continue;
    }
    if (ch === '"') {
      inQuotes = true;
    } else if (ch === ",") {
      row.push(cell);
      cell = "";
    } else if (ch === "\r") {
      if (csvText[i + 1] === "\n") i += 1;
      row.push(cell);
      rows.push(row);
      row = [];
      cell = "";
    } else if (ch === "\n") {
      row.push(cell);
      rows.push(row);
      row = [];
      cell = "";
    } else {
      cell += ch;
    }
  }
  if (cell.length > 0 || row.length > 0) {
    row.push(cell);
    rows.push(row);
  }
  return rows.filter((r) => !(r.length === 1 && r[0] === ""));
}

export type CsvIngestResult =
  | {
      mode: "inline";
      rowCount: number;
      bytes: number;
      inlineText: string;
    }
  | {
      mode: "indexed";
      tableName: string;
      columns: string[];
      rowCount: number;
      bytes: number;
      promptSummary: string;
    };

export interface DataQueryResult {
  rows: Array<Record<string, unknown>>;
  rowCount: number;
  truncated: boolean;
  bytes: number;
}

export class TabularDataSandbox {
  private readonly db: DatabaseSync;
  private closed = false;

  constructor() {
    this.db = new DatabaseSync(":memory:");
    this.db.exec("PRAGMA temp_store = MEMORY;");
  }

  ingestCsv(input: {
    tableName: string;
    csvText: string;
    maxInlineRows?: number;
    maxInlineBytes?: number;
  }): CsvIngestResult {
    if (!SAFE_IDENT_RE.test(input.tableName)) {
      throw new Error(`Invalid table name: ${input.tableName}`);
    }
    const bytes = Buffer.byteLength(input.csvText, "utf8");
    const parsed = parseCsvRows(input.csvText);
    const dataRowCount = Math.max(0, parsed.length - 1);
    const maxRows = input.maxInlineRows ?? MAX_INLINE_CSV_ROWS;
    const maxBytes = input.maxInlineBytes ?? MAX_INLINE_CSV_BYTES;
    if (dataRowCount <= maxRows && bytes <= maxBytes) {
      return {
        mode: "inline",
        rowCount: dataRowCount,
        bytes,
        inlineText: input.csvText,
      };
    }
    const header = parsed[0] ?? [];
    if (header.length === 0) {
      throw new Error("CSV missing header row");
    }
    const seenCols = new Set<string>();
    const columns = header.map((raw, idx) => {
      const cleaned = raw.trim().replace(/[^A-Za-z0-9_]/g, "_");
      const base = SAFE_IDENT_RE.test(cleaned) ? cleaned : `col_${idx}`;
      let name = base;
      let suffix = 2;
      while (seenCols.has(name.toLowerCase())) {
        name = `${base}_${suffix}`;
        suffix += 1;
      }
      seenCols.add(name.toLowerCase());
      return name;
    });
    const colDefs = columns.map((c) => `"${c}" TEXT`).join(", ");
    this.db.exec("PRAGMA query_only = OFF;");
    try {
      this.db.exec(`DROP TABLE IF EXISTS "${input.tableName}";`);
      this.db.exec(`CREATE TABLE "${input.tableName}" (${colDefs});`);
      const placeholders = columns.map(() => "?").join(", ");
      const insert = this.db.prepare(`INSERT INTO "${input.tableName}" VALUES (${placeholders})`);
      this.db.exec("BEGIN;");
      try {
        for (let r = 1; r < parsed.length; r += 1) {
          const row = parsed[r] ?? [];
          const values = columns.map((_, c) => row[c] ?? "");
          insert.run(...values);
        }
        this.db.exec("COMMIT;");
      } catch (err) {
        this.db.exec("ROLLBACK;");
        throw err;
      }
    } finally {
      this.db.exec("PRAGMA query_only = ON;");
    }
    return {
      mode: "indexed",
      tableName: input.tableName,
      columns,
      rowCount: dataRowCount,
      bytes,
      promptSummary: `Table "${input.tableName}" indexed (${dataRowCount} rows, columns: ${columns.join(", ")}). Use data.query with read-only SELECT.`,
    };
  }

  query(sql: string, params: Array<string | number | null> = []): DataQueryResult {
    const trimmed = sql.trim();
    if (!trimmed) throw new Error("SQL query is empty");
    if (trimmed.includes(";") || trimmed.includes("--") || trimmed.includes("/*")) {
      throw new Error("Multi-statement or commented SQL is forbidden");
    }
    if (!/^(?:select|with)\b/i.test(trimmed)) {
      throw new Error("Only read-only SELECT queries are allowed");
    }
    if (FORBIDDEN_SQL_RE.test(trimmed)) {
      throw new Error("Forbidden SQL keyword in read-only query");
    }
    if (/sqlite_(?:master|schema|temp_master)/i.test(trimmed)) {
      throw new Error("System catalog access is forbidden");
    }
    this.db.exec("PRAGMA query_only = ON;");
    const wrapped = `SELECT * FROM (${trimmed}) LIMIT ${MAX_DATA_QUERY_ROWS + 1}`;
    const rawRows = this.db.prepare(wrapped).all(...params) as Array<Record<string, unknown>>;
    const rows: Array<Record<string, unknown>> = [];
    let truncated = rawRows.length > MAX_DATA_QUERY_ROWS;
    let totalBytes = 2;
    const limit = Math.min(rawRows.length, MAX_DATA_QUERY_ROWS);
    for (let i = 0; i < limit; i += 1) {
      const candidate = rawRows[i];
      if (!candidate) continue;
      const rowBytes = Buffer.byteLength(JSON.stringify(candidate), "utf8") + 1;
      if (totalBytes + rowBytes > MAX_DATA_QUERY_BYTES) {
        truncated = true;
        break;
      }
      rows.push(candidate);
      totalBytes += rowBytes;
    }
    return { rows, rowCount: rows.length, truncated, bytes: totalBytes };
  }

  close(): void {
    if (!this.closed && this.db.isOpen) {
      this.closed = true;
      this.db.close();
    }
  }
}

export type DocIngestResult =
  | {
      mode: "inline";
      docId: string;
      pageCount: number;
      inlineText: string;
    }
  | {
      mode: "indexed";
      docId: string;
      pageCount: number;
      promptSummary: string;
    };

export interface DocSearchHit {
  pageNum: number;
  snippet: string;
}

export class PageDocumentIndex {
  private readonly db: DatabaseSync;
  private closed = false;

  constructor() {
    this.db = new DatabaseSync(":memory:");
    this.db.exec(
      "CREATE VIRTUAL TABLE doc_pages USING fts5(doc_id UNINDEXED, page_num UNINDEXED, content);",
    );
  }

  ingestPages(docId: string, pages: readonly string[]): DocIngestResult {
    if (pages.length <= MAX_INLINE_DOC_PAGES) {
      return {
        mode: "inline",
        docId,
        pageCount: pages.length,
        inlineText: pages.map((p, idx) => `[Page ${idx + 1}]\n${p}`).join("\n\n"),
      };
    }
    const del = this.db.prepare("DELETE FROM doc_pages WHERE doc_id = ?");
    const ins = this.db.prepare(
      "INSERT INTO doc_pages(doc_id, page_num, content) VALUES (?, ?, ?)",
    );
    this.db.exec("BEGIN;");
    try {
      del.run(docId);
      for (let i = 0; i < pages.length; i += 1) {
        ins.run(docId, i + 1, pages[i] ?? "");
      }
      this.db.exec("COMMIT;");
    } catch (err) {
      this.db.exec("ROLLBACK;");
      throw err;
    }
    return {
      mode: "indexed",
      docId,
      pageCount: pages.length,
      promptSummary: `Document "${docId}" indexed (${pages.length} pages). Use doc.search and doc.read_page.`,
    };
  }

  search(docId: string, query: string, limit = 10): DocSearchHit[] {
    const safeLimit = Math.max(1, Math.min(limit, 50));
    const safeQuery = query
      .trim()
      .split(/\s+/)
      .filter(Boolean)
      .map((term) => `"${term.replaceAll('"', '""')}"`)
      .join(" ");
    if (!safeQuery) return [];
    const rows = this.db
      .prepare(
        "SELECT page_num AS pageNum, snippet(doc_pages, 2, '[', ']', '...', 12) AS snippet FROM doc_pages WHERE doc_id = ? AND doc_pages MATCH ? ORDER BY bm25(doc_pages) LIMIT ?",
      )
      .all(docId, safeQuery, safeLimit) as Array<{ pageNum: number; snippet: string }>;
    return rows.map((r) => ({ pageNum: Number(r.pageNum), snippet: String(r.snippet) }));
  }

  readPage(docId: string, pageNum: number, maxBytes = MAX_DATA_QUERY_BYTES): string | null {
    const row = this.db
      .prepare("SELECT content FROM doc_pages WHERE doc_id = ? AND page_num = ? LIMIT 1")
      .get(docId, pageNum) as { content: string } | undefined;
    if (!row) return null;
    return truncateUtf8Safe(row.content, maxBytes);
  }

  close(): void {
    if (!this.closed && this.db.isOpen) {
      this.closed = true;
      this.db.close();
    }
  }
}

export interface TurnContextEvent {
  id: string;
  kind: "user" | "assistant" | "tool_result" | "external_data";
  text: string;
  outputRef?: string;
}

export function assembleTurnContext(input: {
  soul: string;
  memoryPack: string;
  skillSummary: string;
  events: readonly TurnContextEvent[];
  maxBytes: number;
  blobs: BlobStorePort;
}): {
  prompt: string;
  totalBytes: number;
  replacedEventIds: string[];
} {
  const fixedParts = [input.soul, input.memoryPack, input.skillSummary];
  const fixedBytes = fixedParts.reduce((acc, s) => acc + Buffer.byteLength(s, "utf8") + 2, 0);
  const working = input.events.map((e) => ({ ...e }));
  const replacedEventIds: string[] = [];

  const measure = () =>
    fixedBytes +
    working.reduce(
      (acc, e) => acc + Buffer.byteLength(`[${e.kind}:${e.id}] ${e.text}`, "utf8") + 1,
      0,
    );

  if (measure() > input.maxBytes) {
    for (const ev of working) {
      if (measure() <= input.maxBytes) break;
      if (ev.kind !== "tool_result") continue;
      const ref = ev.outputRef ?? input.blobs.put(ev.text);
      ev.outputRef = ref;
      ev.text = `[evicted tool_result output_ref=${ref}]`;
      replacedEventIds.push(ev.id);
    }
  }

  const prompt = [...fixedParts, ...working.map((e) => `[${e.kind}:${e.id}] ${e.text}`)].join(
    "\n\n",
  );
  return {
    prompt,
    totalBytes: Buffer.byteLength(prompt, "utf8"),
    replacedEventIds,
  };
}
