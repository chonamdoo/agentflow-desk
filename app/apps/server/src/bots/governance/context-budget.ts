import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { Worker } from "node:worker_threads";

export const MAX_INLINE_TOOL_OUTPUT_BYTES = 16_384;
export const TOOL_PREVIEW_BYTES = 2_048;
export const MAX_INLINE_CSV_ROWS = 200;
export const MAX_INLINE_CSV_BYTES = 32_768;
export const MAX_INGEST_CSV_ROWS = 100_000;
export const MAX_DATA_QUERY_ROWS = 50;
export const MAX_DATA_QUERY_BYTES = 8_192;
export const MAX_SQL_QUERY_LENGTH = 4_096;
export const DEFAULT_DATA_QUERY_TIMEOUT_MS = 1_000;
export const MAX_DATA_QUERY_TIMEOUT_MS = 10_000;
export const MAX_INLINE_DOC_PAGES = 5;
export const MAX_INLINE_DOC_BYTES = 32_768;

const SAFE_IDENT_RE = /^[A-Za-z_][A-Za-z0-9_]{0,63}$/;
const FORBIDDEN_SQL_RE =
  /\b(?:insert|update|delete|drop|alter|create|replace|attach|detach|pragma|pragma_[a-z0-9_]+|vacuum|reindex|begin|commit|rollback|savepoint|release|load_extension|recursive|randomblob|zeroblob|printf|format|sqlite_[a-z0-9_]+)\b/i;

const QUERY_WORKER_SCRIPT = [
  'const { parentPort, workerData } = require("node:worker_threads");',
  'const { DatabaseSync, constants } = require("node:sqlite");',
  "const forbiddenFns = new Set(workerData.forbiddenFns);",
  "const db = new DatabaseSync(workerData.dbPath, { readOnly: true });",
  "try {",
  "  db.setAuthorizer((actionCode, arg1, arg2) => {",
  "    if (actionCode === constants.SQLITE_SELECT) return constants.SQLITE_OK;",
  "    if (actionCode === constants.SQLITE_READ) {",
  '      const table = (arg1 ?? "").toLowerCase();',
  '      if (table.startsWith("sqlite_") || table.startsWith("pragma_")) return constants.SQLITE_DENY;',
  "      return constants.SQLITE_OK;",
  "    }",
  "    if (actionCode === constants.SQLITE_FUNCTION) {",
  '      const fn = (arg2 ?? "").toLowerCase();',
  '      if (forbiddenFns.has(fn) || fn.startsWith("sqlite_") || fn.startsWith("pragma_")) {',
  "        return constants.SQLITE_DENY;",
  "      }",
  "      return constants.SQLITE_OK;",
  "    }",
  "    return constants.SQLITE_DENY;",
  "  });",
  '  const wrapped = "SELECT * FROM (" + workerData.sql + ") LIMIT " + (workerData.maxRows + 1);',
  "  const rawRows = db.prepare(wrapped).all(...workerData.params);",
  "  const rows = [];",
  "  let truncated = rawRows.length > workerData.maxRows;",
  "  let totalBytes = 2;",
  "  const limit = Math.min(rawRows.length, workerData.maxRows);",
  "  for (let i = 0; i < limit; i += 1) {",
  "    const candidate = rawRows[i];",
  "    if (!candidate) continue;",
  '    const rowBytes = Buffer.byteLength(JSON.stringify(candidate), "utf8") + 1;',
  "    if (totalBytes + rowBytes > workerData.maxBytes) {",
  "      truncated = true;",
  "      break;",
  "    }",
  "    rows.push(candidate);",
  "    totalBytes += rowBytes;",
  "  }",
  "  parentPort.postMessage({ ok: true, result: { rows, rowCount: rows.length, truncated, bytes: totalBytes } });",
  "} catch (err) {",
  "  parentPort.postMessage({ ok: false, message: err instanceof Error ? err.message : String(err) });",
  "} finally {",
  "  db.setAuthorizer(null);",
  "  db.close();",
  "}",
].join("\n");

const FORBIDDEN_SQL_FUNCTIONS = [
  "load_extension",
  "randomblob",
  "zeroblob",
  "printf",
  "format",
  "changes",
  "total_changes",
  "last_insert_rowid",
  "fts5",
  "fts5_source_id",
];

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
  if (maxBytes <= 0) return "";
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
  private readonly tempDir: string;
  private readonly dbPath: string;
  private readonly activeWorkers = new Set<Worker>();
  private closed = false;

  constructor() {
    this.tempDir = mkdtempSync(join(tmpdir(), "af-tabular-"));
    this.dbPath = join(this.tempDir, "sandbox.sqlite");
    const initDb = new DatabaseSync(this.dbPath);
    try {
      initDb.exec("PRAGMA journal_mode = DELETE;");
      initDb.exec("PRAGMA max_page_count = 4096;");
    } finally {
      initDb.close();
    }
  }

  ingestCsv(input: {
    tableName: string;
    csvText: string;
    maxInlineRows?: number;
    maxInlineBytes?: number;
  }): CsvIngestResult {
    if (this.closed) {
      throw new Error("TabularDataSandbox is closed");
    }
    if (!SAFE_IDENT_RE.test(input.tableName)) {
      throw new Error(`Invalid table name: ${input.tableName}`);
    }
    const bytes = Buffer.byteLength(input.csvText, "utf8");
    const parsed = parseCsvRows(input.csvText);
    const dataRowCount = Math.max(0, parsed.length - 1);
    if (dataRowCount > MAX_INGEST_CSV_ROWS) {
      throw new Error(`CSV exceeds maximum row limit of ${MAX_INGEST_CSV_ROWS}`);
    }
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
    const db = new DatabaseSync(this.dbPath);
    try {
      db.exec("PRAGMA max_page_count = 4096;");
      db.exec(`DROP TABLE IF EXISTS "${input.tableName}";`);
      db.exec(`CREATE TABLE "${input.tableName}" (${colDefs});`);
      const placeholders = columns.map(() => "?").join(", ");
      const insert = db.prepare(`INSERT INTO "${input.tableName}" VALUES (${placeholders})`);
      db.exec("BEGIN;");
      try {
        for (let r = 1; r < parsed.length; r += 1) {
          const row = parsed[r] ?? [];
          const values = columns.map((_, c) => row[c] ?? "");
          insert.run(...values);
        }
        db.exec("COMMIT;");
      } catch (err) {
        db.exec("ROLLBACK;");
        throw err;
      }
    } finally {
      db.close();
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

  async query(
    sql: string,
    params: Array<string | number | null> = [],
    opts: { timeoutMs?: number } = {},
  ): Promise<DataQueryResult> {
    if (this.closed) {
      throw new Error("TabularDataSandbox is closed");
    }
    const trimmed = sql.trim();
    if (!trimmed) throw new Error("SQL query is empty");
    if (trimmed.length > MAX_SQL_QUERY_LENGTH) {
      throw new Error("SQL query exceeds maximum length");
    }
    if (trimmed.includes(";") || trimmed.includes("--") || trimmed.includes("/*")) {
      throw new Error("Multi-statement or commented SQL is forbidden");
    }
    if (!/^(?:select|with)\b/i.test(trimmed)) {
      throw new Error("Only read-only SELECT queries are allowed");
    }
    if (FORBIDDEN_SQL_RE.test(trimmed)) {
      throw new Error("Forbidden SQL keyword in read-only query");
    }
    const timeoutMs = Math.max(
      10,
      Math.min(opts.timeoutMs ?? DEFAULT_DATA_QUERY_TIMEOUT_MS, MAX_DATA_QUERY_TIMEOUT_MS),
    );
    return await new Promise<DataQueryResult>((resolve, reject) => {
      let settled = false;
      const worker = new Worker(QUERY_WORKER_SCRIPT, {
        eval: true,
        workerData: {
          dbPath: this.dbPath,
          sql: trimmed,
          params,
          maxRows: MAX_DATA_QUERY_ROWS,
          maxBytes: MAX_DATA_QUERY_BYTES,
          forbiddenFns: FORBIDDEN_SQL_FUNCTIONS,
        },
        resourceLimits: {
          maxOldGenerationSizeMb: 64,
        },
      });
      this.activeWorkers.add(worker);

      const finish = (cb: () => void) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        this.activeWorkers.delete(worker);
        void worker.terminate();
        cb();
      };

      const timer = setTimeout(() => {
        finish(() => reject(new Error(`SQL query timed out after ${timeoutMs}ms`)));
      }, timeoutMs);

      worker.on(
        "message",
        (msg: { ok: true; result: DataQueryResult } | { ok: false; message: string }) => {
          if (msg.ok) {
            finish(() => resolve(msg.result));
          } else {
            finish(() => reject(new Error(msg.message)));
          }
        },
      );
      worker.on("error", (err) => {
        finish(() => reject(err));
      });
      worker.on("exit", (code) => {
        if (!settled) {
          finish(() => reject(new Error(`SQL query worker exited unexpectedly (${code})`)));
        }
      });
    });
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    for (const worker of this.activeWorkers) {
      void worker.terminate();
    }
    this.activeWorkers.clear();
    rmSync(this.tempDir, { recursive: true, force: true });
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

  ingestPages(
    docId: string,
    pages: readonly string[],
    opts: { maxInlinePages?: number; maxInlineBytes?: number } = {},
  ): DocIngestResult {
    const maxPages = opts.maxInlinePages ?? MAX_INLINE_DOC_PAGES;
    const maxBytes = opts.maxInlineBytes ?? MAX_INLINE_DOC_BYTES;
    const inlineText = pages.map((p, idx) => `[Page ${idx + 1}]\n${p}`).join("\n\n");
    const totalBytes = Buffer.byteLength(inlineText, "utf8");
    if (pages.length <= maxPages && totalBytes <= maxBytes) {
      return {
        mode: "inline",
        docId,
        pageCount: pages.length,
        inlineText,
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
      promptSummary: `Document "${docId}" indexed (${pages.length} pages, ${totalBytes} bytes). Use doc.search and doc.read_page.`,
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

function measureJoinedParts(parts: readonly string[]): number {
  if (parts.length === 0) return 0;
  let total = (parts.length - 1) * 2;
  for (const part of parts) {
    total += Buffer.byteLength(part, "utf8");
  }
  return total;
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
  exceededMaxBytes: boolean;
  replacedEventIds: string[];
  droppedEventIds: string[];
} {
  const fixedParts = [input.soul, input.memoryPack, input.skillSummary];
  const working = input.events.map((e) => ({ ...e }));
  const replacedEventIds: string[] = [];
  const droppedEventIds: string[] = [];

  const renderParts = () => [...fixedParts, ...working.map((e) => `[${e.kind}:${e.id}] ${e.text}`)];
  const measure = () => measureJoinedParts(renderParts());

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

  if (measure() > input.maxBytes) {
    for (const ev of working) {
      if (measure() <= input.maxBytes) break;
      if (ev.kind !== "external_data") continue;
      const ref = ev.outputRef ?? input.blobs.put(ev.text);
      ev.outputRef = ref;
      ev.text = `[evicted external_data output_ref=${ref}]`;
      replacedEventIds.push(ev.id);
    }
  }

  while (working.length > 0 && measure() > input.maxBytes) {
    const oldest = working.shift();
    if (oldest) droppedEventIds.push(oldest.id);
  }

  const prompt = renderParts().join("\n\n");
  const totalBytes = Buffer.byteLength(prompt, "utf8");
  return {
    prompt,
    totalBytes,
    exceededMaxBytes: totalBytes > input.maxBytes,
    replacedEventIds,
    droppedEventIds,
  };
}
