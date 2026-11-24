import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import {
  type HandoffKind,
  P45_WORKFLOW_LIMITS,
  type P45ActionClass,
  type WorkflowDefinition,
  WorkflowDefinitionSchema,
  type WorkflowPredicate,
  type WorkflowRunRecord,
  type WorkflowStepSpec,
} from "../../../../../packages/contracts/src/p45-workflows.js";
import { runInImmediateSavepoint } from "../watches/occurrence-outbox.js";
import type { HandoffDispatch, HandoffEscalationEvent } from "./handoff-dispatch.js";
import type { WorkflowStore } from "./workflow-store.js";

const FORBIDDEN_PATH_SEGMENTS_LOWER = new Set([".git", ".agent-flow", "agent-flow", ".."]);

const FORBIDDEN_SQL_WORDS = new Set([
  "insert",
  "update",
  "delete",
  "drop",
  "create",
  "alter",
  "attach",
  "detach",
  "pragma",
  "vacuum",
  "reindex",
  "replace",
  "trigger",
  "load_extension",
  "recursive",
  "with",
  "values",
  "explain",
  "analyze",
  "begin",
  "commit",
  "rollback",
  "savepoint",
  "release",
  "join",
  "cross",
  "natural",
  "left",
  "right",
  "full",
  "inner",
  "outer",
  "union",
  "intersect",
  "except",
  "over",
  "window",
  "like",
  "glob",
  "regexp",
  "match",
  "sqlite_master",
  "sqlite_schema",
  "sqlite_temp_master",
  "sqlite_temp_schema",
]);

const MAX_TABULAR_SQL_PAREN_DEPTH = 32;

const ALLOWED_TABULAR_SQL_FUNCTIONS = new Set([
  "count",
  "sum",
  "avg",
  "min",
  "max",
  "length",
  "lower",
  "upper",
  "substr",
  "trim",
  "ltrim",
  "rtrim",
  "abs",
  "round",
  "coalesce",
  "ifnull",
  "nullif",
  "typeof",
  "cast",
]);

const NON_FUNCTION_SQL_KEYWORDS = new Set([
  "select",
  "from",
  "where",
  "and",
  "or",
  "not",
  "in",
  "as",
  "case",
  "when",
  "then",
  "else",
  "end",
  "between",
  "having",
  "is",
  "distinct",
  "all",
]);

const POST_FROM_CLAUSES = new Set(["where", "group", "having", "order", "limit"]);

const ELEVATED_CLASSES_BLOCKED_ON_LOW_CEILING = new Set<P45ActionClass>([
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
]);

export interface WorkflowPolicyPort {
  decide: (input: {
    readonly botId: string;
    readonly runId: string;
    readonly tool: string;
    readonly actionClass: P45ActionClass;
    readonly reversible: boolean;
    readonly target: string;
    readonly payloadSha256: string;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
  }) => { readonly kind: "allow" | "ask" | "deny"; readonly rule: string };
}

export interface JailedScratchFilePort {
  readFile: (botId: string, relPath: string) => Promise<string> | string;
  writeFile: (botId: string, relPath: string, content: string) => Promise<void> | void;
}

export interface ConnectorReadPort {
  isVerifiedReadOnly?: (botId: string, connectorId: string) => boolean;
  read: (input: {
    readonly botId: string;
    readonly connectorId: string;
    readonly operation: string;
    readonly params: Record<string, unknown>;
  }) =>
    | Promise<{ readonly data: unknown; readonly trustedOrigin?: boolean }>
    | { readonly data: unknown; readonly trustedOrigin?: boolean };
}

export interface JailCodeExecPort {
  run: (input: {
    readonly botId: string;
    readonly scratchSubdir: string;
    readonly command: string;
    readonly args: ReadonlyArray<string>;
    readonly shell: false;
  }) =>
    | Promise<{ readonly exitCode: number; readonly stdout: string }>
    | { readonly exitCode: number; readonly stdout: string };
}

export interface WorkflowApprovalRequest {
  readonly workflowRunId: string;
  readonly botId: string;
  readonly stepIndex: number;
  readonly actionClass: P45ActionClass;
  readonly rule: string;
  readonly taint: 0 | 1;
  readonly authorityCeiling: number;
}

export interface WorkflowRunnerOptions {
  readonly store: WorkflowStore;
  readonly handoffs: HandoffDispatch;
  readonly policy: WorkflowPolicyPort;
  readonly files: JailedScratchFilePort;
  readonly connectors: ConnectorReadPort;
  readonly codeExec: JailCodeExecPort;
  readonly allowedCodeCommands: ReadonlySet<string>;
  readonly onApprovalNeeded?: (req: WorkflowApprovalRequest) => void;
  readonly onHandoffExpired?: (ev: HandoffEscalationEvent) => void;
}

export interface WorkflowExecutionOutcome {
  readonly run: WorkflowRunRecord;
  readonly totalLlmCalls: number;
  readonly pendingHandoff?: {
    readonly handoffId: string;
    readonly generation: number;
    readonly kind: HandoffKind;
    readonly rawToken: string;
  };
  readonly failureCode?: string;
}

export function computeWorkflowDefinitionSha256(definition: WorkflowDefinition): string {
  return createHash("sha256").update(JSON.stringify(definition), "utf8").digest("hex");
}

function assertSafeScratchRelativePath(relPath: string): void {
  if (relPath.startsWith("/") || relPath.includes("\\") || relPath.includes("\0")) {
    throw new Error("E_WF_UNSAFE_PATH");
  }
  const segments = relPath.split("/").filter((s) => s.length > 0);
  if (segments.length === 0) {
    throw new Error("E_WF_UNSAFE_PATH");
  }
  for (const segment of segments) {
    if (FORBIDDEN_PATH_SEGMENTS_LOWER.has(segment.toLowerCase())) {
      throw new Error("E_WF_CODE_IN_REPO");
    }
  }
}

function evaluatePredicate(state: Record<string, unknown>, predicate: WorkflowPredicate): boolean {
  const actual = Object.hasOwn(state, predicate.stateKey) ? state[predicate.stateKey] : undefined;
  switch (predicate.op) {
    case "exists":
      return actual !== undefined && actual !== null;
    case "non_empty":
      if (typeof actual === "string") return actual.trim().length > 0;
      if (Array.isArray(actual)) return actual.length > 0;
      if (actual && typeof actual === "object") return Object.keys(actual).length > 0;
      return false;
    case "equals":
      return actual === predicate.expected;
    case "not_equals":
      return actual !== predicate.expected;
    case "gt":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual > predicate.expected
      );
    case "gte":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual >= predicate.expected
      );
    case "lt":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual < predicate.expected
      );
    case "lte":
      return (
        typeof actual === "number" &&
        typeof predicate.expected === "number" &&
        actual <= predicate.expected
      );
  }
}

export function parseCsvRfc4180(csvText: string): Array<Record<string, string | number>> {
  const rows: string[][] = [];
  let currentRow: string[] = [];
  let field = "";
  let inQuotes = false;

  for (let i = 0; i < csvText.length; i += 1) {
    const ch = csvText[i];
    if (inQuotes) {
      if (ch === '"') {
        if (csvText[i + 1] === '"') {
          field += '"';
          i += 1;
        } else {
          inQuotes = false;
        }
      } else {
        field += ch;
      }
      continue;
    }
    if (ch === '"') {
      inQuotes = true;
    } else if (ch === ",") {
      currentRow.push(field);
      field = "";
    } else if (ch === "\r") {
      if (csvText[i + 1] === "\n") {
        i += 1;
      }
      currentRow.push(field);
      rows.push(currentRow);
      currentRow = [];
      field = "";
    } else if (ch === "\n") {
      currentRow.push(field);
      rows.push(currentRow);
      currentRow = [];
      field = "";
    } else {
      field += ch;
    }
  }
  if (field.length > 0 || currentRow.length > 0) {
    currentRow.push(field);
    rows.push(currentRow);
  }

  const headerRow = rows[0];
  if (!headerRow || headerRow.length === 0) {
    return [];
  }
  const usedHeaders = new Set<string>();
  const headers = headerRow.map((h, idx) => {
    const base = h.trim().replace(/[^a-zA-Z0-9_]/g, "_");
    const safeBase = /^[a-zA-Z_][a-zA-Z0-9_]*$/.test(base) ? base : `col_${idx + 1}`;
    let colName = safeBase;
    let suffix = 2;
    while (usedHeaders.has(colName)) {
      colName = `${safeBase}_${suffix}`;
      suffix += 1;
    }
    usedHeaders.add(colName);
    return colName;
  });
  const parsed: Array<Record<string, string | number>> = [];
  for (let r = 1; r < rows.length; r += 1) {
    const dataRow = rows[r];
    if (!dataRow || (dataRow.length === 1 && dataRow[0]?.trim() === "")) {
      continue;
    }
    const obj: Record<string, string | number> = {};
    for (let c = 0; c < headers.length; c += 1) {
      const colName = headers[c];
      if (!colName) {
        continue;
      }
      const rawCell = (dataRow[c] ?? "").trim();
      if (/^-?(0|[1-9][0-9]*)(\.[0-9]+)?$/.test(rawCell)) {
        const asNum = Number(rawCell);
        obj[colName] = Number.isFinite(asNum) ? asNum : rawCell;
      } else {
        obj[colName] = rawCell;
      }
    }
    parsed.push(obj);
  }
  return parsed;
}

type TabularSqlToken =
  | { readonly kind: "word"; readonly lower: string }
  | { readonly kind: "quoted_ident"; readonly text: string }
  | { readonly kind: "string" }
  | { readonly kind: "number" }
  | { readonly kind: "lparen" }
  | { readonly kind: "rparen" }
  | { readonly kind: "op"; readonly text: string };

function tokenizeTabularSql(sql: string): TabularSqlToken[] {
  const tokens: TabularSqlToken[] = [];
  let i = 0;
  const len = sql.length;

  while (i < len) {
    const ch = sql[i] ?? "";
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      i += 1;
      continue;
    }
    if (ch === "\0") {
      throw new Error("E_TABULAR_SQL_INVALID_CHAR");
    }
    if (ch === ";") {
      throw new Error("E_TABULAR_SQL_MULTI_STATEMENT");
    }
    if (ch === "`" || ch === "[" || ch === "]") {
      throw new Error("E_TABULAR_SQL_UNSUPPORTED_QUOTE");
    }
    if (ch === "-" && sql[i + 1] === "-") {
      throw new Error("E_TABULAR_SQL_COMMENT_FORBIDDEN");
    }
    if (ch === "/" && sql[i + 1] === "*") {
      throw new Error("E_TABULAR_SQL_COMMENT_FORBIDDEN");
    }
    if (ch === "|" && sql[i + 1] === "|") {
      throw new Error("E_TABULAR_SQL_CONCAT_FORBIDDEN");
    }
    if (ch === "'") {
      i += 1;
      let closed = false;
      while (i < len) {
        if (sql[i] === "'") {
          if (sql[i + 1] === "'") {
            i += 2;
            continue;
          }
          i += 1;
          closed = true;
          break;
        }
        i += 1;
      }
      if (!closed) {
        throw new Error("E_TABULAR_SQL_UNTERMINATED_STRING");
      }
      tokens.push({ kind: "string" });
      continue;
    }
    if (ch === '"') {
      i += 1;
      let closed = false;
      let ident = "";
      while (i < len) {
        if (sql[i] === '"') {
          if (sql[i + 1] === '"') {
            ident += '"';
            i += 2;
            continue;
          }
          i += 1;
          closed = true;
          break;
        }
        ident += sql[i] ?? "";
        i += 1;
      }
      if (!closed) {
        throw new Error("E_TABULAR_SQL_UNTERMINATED_IDENT");
      }
      tokens.push({ kind: "quoted_ident", text: ident });
      continue;
    }
    if (ch === "(") {
      tokens.push({ kind: "lparen" });
      i += 1;
      continue;
    }
    if (ch === ")") {
      tokens.push({ kind: "rparen" });
      i += 1;
      continue;
    }
    if (/[a-zA-Z_]/.test(ch)) {
      let end = i + 1;
      while (end < len && /[a-zA-Z0-9_]/.test(sql[end] ?? "")) {
        end += 1;
      }
      tokens.push({ kind: "word", lower: sql.slice(i, end).toLowerCase() });
      i = end;
      continue;
    }
    if (/[0-9]/.test(ch)) {
      let end = i + 1;
      while (end < len && /[0-9.]/.test(sql[end] ?? "")) {
        end += 1;
      }
      tokens.push({ kind: "number" });
      i = end;
      continue;
    }
    if (/[,.*+\-/%!=<>]/.test(ch)) {
      tokens.push({ kind: "op", text: ch });
      i += 1;
      continue;
    }
    throw new Error("E_TABULAR_SQL_INVALID_CHAR");
  }
  return tokens;
}

function assertReadOnlyTabularSql(sql: string): string {
  const trimmed = sql.trim();
  const tokens = tokenizeTabularSql(trimmed);
  const first = tokens[0];
  if (first?.kind !== "word" || first.lower !== "select") {
    throw new Error("E_TABULAR_SQL_READ_ONLY_REQUIRED");
  }

  let selectCount = 0;
  let fromIndex = -1;
  let fromCount = 0;
  let parenDepth = 0;

  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i];
    if (!tok) {
      continue;
    }
    if (tok.kind === "word") {
      if (
        FORBIDDEN_SQL_WORDS.has(tok.lower) ||
        tok.lower.startsWith("pragma_") ||
        tok.lower.startsWith("sqlite_")
      ) {
        throw new Error("E_TABULAR_SQL_FORBIDDEN_KEYWORD");
      }
      if (tok.lower === "select") {
        if (parenDepth !== 0) {
          throw new Error("E_TABULAR_SQL_SUBQUERY_FORBIDDEN");
        }
        selectCount += 1;
      } else if (tok.lower === "from") {
        if (parenDepth !== 0) {
          throw new Error("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED");
        }
        fromCount += 1;
        fromIndex = i;
      } else if (tok.lower === "in" && tokens[i + 1]?.kind !== "lparen") {
        throw new Error("E_TABULAR_SQL_IN_LIST_REQUIRED");
      }
    } else if (tok.kind === "quoted_ident") {
      const lowered = tok.text.toLowerCase();
      if (lowered.startsWith("pragma_") || lowered.startsWith("sqlite_")) {
        throw new Error("E_TABULAR_SQL_FORBIDDEN_KEYWORD");
      }
    } else if (tok.kind === "lparen") {
      parenDepth += 1;
      if (parenDepth > MAX_TABULAR_SQL_PAREN_DEPTH) {
        throw new Error("E_TABULAR_SQL_PAREN_DEPTH_EXCEEDED");
      }
      const prev = tokens[i - 1];
      if (prev) {
        if (prev.kind === "quoted_ident" || prev.kind === "string" || prev.kind === "number") {
          throw new Error("E_TABULAR_SQL_QUOTED_FUNCTION_FORBIDDEN");
        }
        if (
          prev.kind === "word" &&
          !NON_FUNCTION_SQL_KEYWORDS.has(prev.lower) &&
          !ALLOWED_TABULAR_SQL_FUNCTIONS.has(prev.lower)
        ) {
          throw new Error(`E_TABULAR_SQL_FUNCTION_NOT_ALLOWED:${prev.lower}`);
        }
      }
    } else if (tok.kind === "rparen") {
      parenDepth -= 1;
      if (parenDepth < 0) {
        throw new Error("E_TABULAR_SQL_UNBALANCED_PARENS");
      }
    }
  }

  if (parenDepth !== 0) {
    throw new Error("E_TABULAR_SQL_UNBALANCED_PARENS");
  }

  if (selectCount !== 1) {
    throw new Error("E_TABULAR_SQL_SUBQUERY_FORBIDDEN");
  }
  if (fromCount !== 1 || fromIndex < 0) {
    throw new Error("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED");
  }

  const tableTok = tokens[fromIndex + 1];
  const isRowsTable =
    (tableTok?.kind === "word" && tableTok.lower === "rows") ||
    (tableTok?.kind === "quoted_ident" && tableTok.text === "rows");
  if (!isRowsTable) {
    throw new Error("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED");
  }

  let afterFromIdx = fromIndex + 2;
  const maybeAliasOrClause = tokens[afterFromIdx];
  if (maybeAliasOrClause?.kind === "word" && maybeAliasOrClause.lower === "as") {
    const aliasTok = tokens[afterFromIdx + 1];
    if (!aliasTok || (aliasTok.kind !== "word" && aliasTok.kind !== "quoted_ident")) {
      throw new Error("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED");
    }
    afterFromIdx += 2;
  } else if (
    maybeAliasOrClause?.kind === "word" &&
    !POST_FROM_CLAUSES.has(maybeAliasOrClause.lower)
  ) {
    afterFromIdx += 1;
  }

  const nextTok = tokens[afterFromIdx];
  if (nextTok !== undefined) {
    if (nextTok.kind !== "word" || !POST_FROM_CLAUSES.has(nextTok.lower)) {
      throw new Error("E_TABULAR_SQL_SINGLE_TABLE_REQUIRED");
    }
  }

  return trimmed;
}

export function executeBoundedTabularQuery(input: {
  readonly format: "csv" | "json";
  readonly source: unknown;
  readonly sql: string;
  readonly maxRows: number;
  readonly maxOutputBytes: number;
}): {
  readonly rows: Array<Record<string, unknown>>;
  readonly rowCount: number;
  readonly truncated: boolean;
  readonly outputBytes: number;
} {
  const safeSql = assertReadOnlyTabularSql(input.sql);
  let records: Array<Record<string, unknown>>;
  if (input.format === "csv") {
    if (typeof input.source !== "string") {
      throw new Error("E_TABULAR_CSV_STRING_REQUIRED");
    }
    if (Buffer.byteLength(input.source, "utf8") > P45_WORKFLOW_LIMITS.maxTabularInputBytes) {
      throw new Error("E_TABULAR_INPUT_TOO_LARGE");
    }
    records = parseCsvRfc4180(input.source);
  } else {
    if (
      typeof input.source === "string" &&
      Buffer.byteLength(input.source, "utf8") > P45_WORKFLOW_LIMITS.maxTabularInputBytes
    ) {
      throw new Error("E_TABULAR_INPUT_TOO_LARGE");
    }
    const raw = typeof input.source === "string" ? JSON.parse(input.source) : input.source;
    if (!Array.isArray(raw)) {
      throw new Error("E_TABULAR_JSON_ARRAY_REQUIRED");
    }
    records = raw.filter(
      (item): item is Record<string, unknown> =>
        item !== null && typeof item === "object" && !Array.isArray(item),
    );
  }

  if (records.length > P45_WORKFLOW_LIMITS.maxTabularInputRows) {
    throw new Error("E_TABULAR_INPUT_TOO_MANY_ROWS");
  }

  const origToCol = new Map<string, string>();
  const usedCols = new Set<string>();
  for (const rec of records) {
    for (const origKey of Object.keys(rec)) {
      if (origToCol.has(origKey)) {
        continue;
      }
      const base = origKey.replace(/[^a-zA-Z0-9_]/g, "_");
      const safeBase = /^[a-zA-Z_][a-zA-Z0-9_]*$/.test(base) ? base : `col_${origToCol.size + 1}`;
      let colName = safeBase;
      let suffix = 2;
      while (usedCols.has(colName)) {
        colName = `${safeBase}_${suffix}`;
        suffix += 1;
      }
      usedCols.add(colName);
      origToCol.set(origKey, colName);
    }
  }

  const columns = Array.from(origToCol.entries()).map(([origKey, colName]) => ({
    origKey,
    colName,
  }));
  const memDb = new DatabaseSync(":memory:");
  try {
    if (columns.length === 0) {
      memDb.exec("CREATE TABLE rows (__empty TEXT)");
    } else {
      const colDefs = columns.map((c) => `"${c.colName}"`).join(", ");
      memDb.exec(`CREATE TABLE rows (${colDefs})`);
      const placeholders = columns.map(() => "?").join(", ");
      const insertStmt = memDb.prepare(`INSERT INTO rows (${colDefs}) VALUES (${placeholders})`);
      for (const rec of records) {
        const vals = columns.map((c) => {
          const val = rec[c.origKey];
          if (val === undefined || val === null) return null;
          if (typeof val === "string" || typeof val === "number") return val;
          if (typeof val === "boolean") return val ? 1 : 0;
          return JSON.stringify(val);
        });
        insertStmt.run(...vals);
      }
    }

    const effectiveMaxRows = Math.min(
      Math.max(1, input.maxRows),
      P45_WORKFLOW_LIMITS.maxTabularRows,
    );
    const effectiveMaxBytes = Math.min(
      Math.max(64, input.maxOutputBytes),
      P45_WORKFLOW_LIMITS.handedInputMaxBytes,
    );

    memDb.exec("PRAGMA trusted_schema = OFF; PRAGMA query_only = ON;");
    const stmt = memDb.prepare(safeSql);
    const boundedRows: Array<Record<string, unknown>> = [];
    let truncated = false;
    let seenCount = 0;

    for (const row of stmt.iterate() as IterableIterator<Record<string, unknown>>) {
      seenCount += 1;
      if (seenCount > effectiveMaxRows) {
        truncated = true;
        break;
      }
      for (const cell of Object.values(row)) {
        if (cell instanceof Uint8Array || Buffer.isBuffer(cell)) {
          throw new Error("E_TABULAR_BLOB_FORBIDDEN");
        }
        if (typeof cell === "string" && Buffer.byteLength(cell, "utf8") > effectiveMaxBytes) {
          throw new Error("E_TABULAR_CELL_TOO_LARGE");
        }
      }
      boundedRows.push(row);
      const bytes = Buffer.byteLength(JSON.stringify(boundedRows), "utf8");
      if (bytes > effectiveMaxBytes) {
        boundedRows.pop();
        truncated = true;
        break;
      }
    }

    const finalBytes = Buffer.byteLength(JSON.stringify(boundedRows), "utf8");
    return {
      rows: boundedRows,
      rowCount: boundedRows.length,
      truncated,
      outputBytes: finalBytes,
    };
  } finally {
    memDb.close();
  }
}

export function capValueForHandoff(
  value: unknown,
  maxBytes: number,
): {
  readonly capped: unknown;
  readonly bytes: number;
  readonly truncated: boolean;
} {
  const serialized = JSON.stringify(value ?? null);
  const bytes = Buffer.byteLength(serialized, "utf8");
  if (bytes <= maxBytes) {
    return { capped: value, bytes, truncated: false };
  }
  const chars = Array.from(serialized);
  let low = 0;
  let high = chars.length;
  let bestPreview = "";
  while (low <= high) {
    const mid = Math.floor((low + high) / 2);
    const candidatePreview = chars.slice(0, mid).join("");
    const candidateBytes = Buffer.byteLength(
      JSON.stringify({ truncated: true, preview: candidatePreview }),
      "utf8",
    );
    if (candidateBytes <= maxBytes) {
      bestPreview = candidatePreview;
      low = mid + 1;
    } else {
      high = mid - 1;
    }
  }
  const envelope = { truncated: true, preview: bestPreview };
  const envBytes = Buffer.byteLength(JSON.stringify(envelope), "utf8");
  return { capped: envelope, bytes: envBytes, truncated: true };
}

function sha256Hex(value: unknown): string {
  return createHash("sha256")
    .update(JSON.stringify(value ?? null), "utf8")
    .digest("hex");
}

function isHandoffStep(
  step: WorkflowStepSpec,
): step is Extract<WorkflowStepSpec, { kind: HandoffKind }> {
  return (
    step.kind === "ai" ||
    step.kind === "review" ||
    step.kind === "ask_owner" ||
    step.kind === "delegate_af"
  );
}

function actionClassForHandoff(kind: HandoffKind): P45ActionClass {
  switch (kind) {
    case "delegate_af":
      return "af_delegate";
    case "ai":
    case "review":
      return "read_remote";
    case "ask_owner":
      return "read_local";
  }
}

export class WorkflowRunner {
  private readonly store: WorkflowStore;
  private readonly handoffs: HandoffDispatch;
  private readonly policy: WorkflowPolicyPort;
  private readonly files: JailedScratchFilePort;
  private readonly connectors: ConnectorReadPort;
  private readonly codeExec: JailCodeExecPort;
  private readonly allowedCodeCommands: ReadonlySet<string>;
  private readonly onApprovalNeeded?: (req: WorkflowApprovalRequest) => void;
  private readonly onHandoffExpired?: (ev: HandoffEscalationEvent) => void;

  constructor(options: WorkflowRunnerOptions) {
    this.store = options.store;
    this.handoffs = options.handoffs;
    this.policy = options.policy;
    this.files = options.files;
    this.connectors = options.connectors;
    this.codeExec = options.codeExec;
    this.allowedCodeCommands = new Set(options.allowedCodeCommands);
    this.onApprovalNeeded = options.onApprovalNeeded;
    this.onHandoffExpired = options.onHandoffExpired;
  }

  private evaluatePolicyAndCeiling(input: {
    readonly botId: string;
    readonly workflowRunId: string;
    readonly stepIndex: number;
    readonly tool: string;
    readonly actionClass: P45ActionClass;
    readonly reversible: boolean;
    readonly target: string;
    readonly payload: unknown;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
  }):
    | { readonly allowed: true }
    | {
        readonly allowed: false;
        readonly status: "NEEDS_YOU" | "FAILED";
        readonly code: string;
        readonly rule: string;
        readonly approvalReq?: WorkflowApprovalRequest;
      } {
    if (
      (input.taint === 1 || input.authorityCeiling <= 1) &&
      ELEVATED_CLASSES_BLOCKED_ON_LOW_CEILING.has(input.actionClass)
    ) {
      const rule =
        input.taint === 1 ? "tainted_chain_ceiling_ask" : "authority_ceiling_requires_approval";
      return {
        allowed: false,
        status: "NEEDS_YOU",
        code: "E_POLICY_ASK_CEILING",
        rule,
        approvalReq: {
          workflowRunId: input.workflowRunId,
          botId: input.botId,
          stepIndex: input.stepIndex,
          actionClass: input.actionClass,
          rule,
          taint: input.taint,
          authorityCeiling: input.authorityCeiling,
        },
      };
    }

    const decision = this.policy.decide({
      botId: input.botId,
      runId: input.workflowRunId,
      tool: input.tool,
      actionClass: input.actionClass,
      reversible: input.reversible,
      target: input.target,
      payloadSha256: sha256Hex(input.payload),
      taint: input.taint,
      authorityCeiling: input.authorityCeiling,
      policyEpoch: input.policyEpoch,
    });

    if (decision.kind === "allow") {
      return { allowed: true };
    }
    if (decision.kind === "ask") {
      return {
        allowed: false,
        status: "NEEDS_YOU",
        code: "E_POLICY_ASK",
        rule: decision.rule,
        approvalReq: {
          workflowRunId: input.workflowRunId,
          botId: input.botId,
          stepIndex: input.stepIndex,
          actionClass: input.actionClass,
          rule: decision.rule,
          taint: input.taint,
          authorityCeiling: input.authorityCeiling,
        },
      };
    }
    return {
      allowed: false,
      status: "FAILED",
      code: "E_POLICY_DENY",
      rule: decision.rule,
    };
  }

  async startRun(input: {
    readonly workflowRunId: string;
    readonly definition: WorkflowDefinition;
    readonly initialState: Record<string, unknown>;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
    readonly nowMs: number;
  }): Promise<WorkflowExecutionOutcome> {
    const def = WorkflowDefinitionSchema.parse(input.definition);
    const definitionSha256 = computeWorkflowDefinitionSha256(def);
    this.store.createRun({
      workflowRunId: input.workflowRunId,
      workflowId: def.workflowId,
      definitionVersion: def.version,
      definitionSha256,
      botId: def.botId,
      stepCount: def.steps.length,
      initialState: input.initialState,
      taint: input.taint,
      authorityCeiling: input.authorityCeiling,
      policyEpoch: input.policyEpoch,
      nowMs: input.nowMs,
    });
    return this.executeFromCurrentStep(input.workflowRunId, def, input.nowMs);
  }

  async resumeAfterHandoff(input: {
    readonly workflowRunId: string;
    readonly definition: WorkflowDefinition;
    readonly handoffId: string;
    readonly generation: number;
    readonly rawToken: string;
    readonly output: unknown;
    readonly nowMs: number;
  }): Promise<WorkflowExecutionOutcome> {
    const def = WorkflowDefinitionSchema.parse(input.definition);
    const definitionSha256 = computeWorkflowDefinitionSha256(def);
    const boundedOutput = capValueForHandoff(input.output, P45_WORKFLOW_LIMITS.handedInputMaxBytes);

    let expiredEscalation: HandoffEscalationEvent | null = null;
    const atomicResult = runInImmediateSavepoint<
      | { readonly continueExecution: true; readonly run: WorkflowRunRecord }
      | {
          readonly continueExecution: false;
          readonly run: WorkflowRunRecord;
          readonly failureCode?: string;
        }
    >(this.store.db, "wf_resume", () => {
      const run = this.store.getRun(input.workflowRunId);
      if (!run) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      if (
        def.workflowId !== run.workflowId ||
        def.version !== run.definitionVersion ||
        definitionSha256 !== run.definitionSha256 ||
        def.botId !== run.botId ||
        def.steps.length !== run.stepCount
      ) {
        return {
          continueExecution: false,
          run,
          failureCode: "E_WORKFLOW_DEFINITION_MISMATCH",
        };
      }
      if (run.status !== "WAITING_HANDOFF") {
        return {
          continueExecution: false,
          run,
          failureCode: "E_WORKFLOW_NOT_WAITING_HANDOFF",
        };
      }

      const step = def.steps[run.currentStepIndex];
      if (!step || !isHandoffStep(step)) {
        return {
          continueExecution: false,
          run,
          failureCode: "E_WORKFLOW_STEP_INVALID",
        };
      }

      const consumed = this.handoffs.consumeHandoff({
        handoffId: input.handoffId,
        generation: input.generation,
        rawToken: input.rawToken,
        result: boundedOutput.capped,
        nowMs: input.nowMs,
        expectedWorkflowRunId: run.workflowRunId,
        expectedStepIndex: run.currentStepIndex,
        onEscalationCard: (ev) => {
          expiredEscalation = ev;
        },
      });

      if (!consumed.ok) {
        if (consumed.reason === "expired") {
          const needsYouRun = this.store.updateRunProgress({
            workflowRunId: run.workflowRunId,
            expectedStateSeq: run.stateSeq,
            status: "NEEDS_YOU",
            completedSteps: run.completedSteps,
            currentStepIndex: run.currentStepIndex,
            state: JSON.parse(run.stateJson) as Record<string, unknown>,
            taint: run.taint,
            authorityCeiling: run.authorityCeiling,
            nowMs: input.nowMs,
          });
          return {
            continueExecution: false,
            run: needsYouRun,
            failureCode: "E_HANDOFF_EXPIRED",
          };
        }
        return {
          continueExecution: false,
          run,
          failureCode: `E_HANDOFF_${consumed.reason.toUpperCase()}`,
        };
      }

      const state = JSON.parse(run.stateJson) as Record<string, unknown>;
      state[step.outputKey] = boundedOutput.capped;
      const llmCalls = step.kind === "ai" || step.kind === "review" ? 1 : 0;

      this.store.recordStepExecution({
        workflowRunId: run.workflowRunId,
        stepIndex: run.currentStepIndex,
        kind: step.kind,
        status: "succeeded",
        inputPayload: { handoffId: input.handoffId, generation: input.generation },
        outputPayload: boundedOutput.capped,
        llmCalls,
        startedAt: consumed.record.createdAt,
        endedAt: input.nowMs,
      });

      const nextIndex = run.currentStepIndex + 1;
      const nextCompleted = run.completedSteps + 1;
      const finished = nextIndex >= def.steps.length && nextCompleted === def.steps.length;

      const updated = this.store.updateRunProgress({
        workflowRunId: run.workflowRunId,
        expectedStateSeq: run.stateSeq,
        status: finished ? "SUCCEEDED" : "RUNNING",
        completedSteps: nextCompleted,
        currentStepIndex: nextIndex,
        state,
        taint: run.taint,
        authorityCeiling: run.authorityCeiling,
        nowMs: input.nowMs,
      });

      return {
        continueExecution: !finished,
        run: updated,
      };
    });

    if (expiredEscalation && this.onHandoffExpired) {
      this.onHandoffExpired(expiredEscalation);
    }

    if (!atomicResult.continueExecution) {
      return {
        run: atomicResult.run,
        totalLlmCalls: this.store.getTotalLlmCalls(input.workflowRunId),
        ...(atomicResult.failureCode ? { failureCode: atomicResult.failureCode } : {}),
      };
    }

    return this.executeFromCurrentStep(input.workflowRunId, def, input.nowMs);
  }

  private async executeFromCurrentStep(
    workflowRunId: string,
    def: WorkflowDefinition,
    nowMs: number,
  ): Promise<WorkflowExecutionOutcome> {
    const maxCumulativeTransitions = def.steps.length * 4;

    while (true) {
      const run = this.store.getRun(workflowRunId);
      if (!run) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      if (run.stateSeq >= maxCumulativeTransitions) {
        const failedLoop = this.store.updateRunProgress({
          workflowRunId,
          expectedStateSeq: run.stateSeq,
          status: "FAILED",
          completedSteps: run.completedSteps,
          currentStepIndex: run.currentStepIndex,
          state: JSON.parse(run.stateJson) as Record<string, unknown>,
          taint: run.taint,
          authorityCeiling: run.authorityCeiling,
          nowMs,
        });
        return {
          run: failedLoop,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
          failureCode: "E_WORKFLOW_MAX_ITERATIONS",
        };
      }
      if (run.currentStepIndex >= def.steps.length) {
        if (run.completedSteps !== def.steps.length) {
          const failedIncomplete = this.store.updateRunProgress({
            workflowRunId,
            expectedStateSeq: run.stateSeq,
            status: "FAILED",
            completedSteps: run.completedSteps,
            currentStepIndex: run.currentStepIndex,
            state: JSON.parse(run.stateJson) as Record<string, unknown>,
            taint: run.taint,
            authorityCeiling: run.authorityCeiling,
            nowMs,
          });
          return {
            run: failedIncomplete,
            totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
            failureCode: "E_WORKFLOW_INCOMPLETE_STEPS",
          };
        }
        return { run, totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId) };
      }

      const step = def.steps[run.currentStepIndex];
      if (!step) {
        throw new Error("E_WORKFLOW_STEP_OUT_OF_RANGE");
      }

      const state = JSON.parse(run.stateJson) as Record<string, unknown>;
      let nextTaint: 0 | 1 = run.taint;
      let nextCeiling = run.authorityCeiling;

      if (isHandoffStep(step)) {
        const policyCheck = this.evaluatePolicyAndCeiling({
          botId: run.botId,
          workflowRunId,
          stepIndex: run.currentStepIndex,
          tool: `workflow.handoff.${step.kind}`,
          actionClass: actionClassForHandoff(step.kind),
          reversible: step.kind !== "delegate_af",
          target: step.kind === "delegate_af" ? step.repoId : step.stepName,
          payload: step,
          taint: nextTaint,
          authorityCeiling: nextCeiling,
          policyEpoch: run.policyEpoch,
        });

        if (!policyCheck.allowed) {
          const blocked = runInImmediateSavepoint(this.store.db, "wf_hoff_deny", () => {
            this.store.recordStepExecution({
              workflowRunId,
              stepIndex: run.currentStepIndex,
              kind: step.kind,
              status: "failed",
              inputPayload: { stepName: step.stepName },
              outputPayload: { error: policyCheck.code, rule: policyCheck.rule },
              llmCalls: 0,
              startedAt: nowMs,
              endedAt: nowMs,
            });
            return this.store.updateRunProgress({
              workflowRunId,
              expectedStateSeq: run.stateSeq,
              status: policyCheck.status,
              completedSteps: run.completedSteps,
              currentStepIndex: run.currentStepIndex,
              state,
              taint: nextTaint,
              authorityCeiling: nextCeiling,
              nowMs,
            });
          });
          if (policyCheck.approvalReq) {
            this.onApprovalNeeded?.(policyCheck.approvalReq);
          }
          return {
            run: blocked,
            totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
            failureCode: policyCheck.code,
          };
        }

        const pickedInputs: Record<string, unknown> = {};
        for (const key of step.inputStateKeys) {
          if (Object.hasOwn(state, key)) {
            pickedInputs[key] = state[key];
          }
        }
        const boundedInput = capValueForHandoff(
          pickedInputs,
          P45_WORKFLOW_LIMITS.handedInputMaxBytes,
        );
        const goal: Record<string, unknown> = {
          stepName: step.stepName,
          kind: step.kind,
          inputs: boundedInput.capped,
          truncated: boundedInput.truncated,
          taint: nextTaint,
          authorityCeiling: nextCeiling,
        };
        if (step.kind === "ai" || step.kind === "review") {
          goal.goalPrompt = step.goalPrompt;
        } else if (step.kind === "ask_owner") {
          goal.question = step.question;
        } else {
          goal.repoId = step.repoId;
          goal.taskSummary = step.taskSummary;
        }

        const { waiting, issued } = runInImmediateSavepoint(this.store.db, "wf_hoff_iss", () => {
          const issuedHandoff = this.handoffs.issueHandoff({
            workflowRunId,
            stepIndex: run.currentStepIndex,
            kind: step.kind,
            goal,
            deadlineAt: nowMs + step.deadlineMs,
            nowMs,
            dispatchImmediately: true,
          });

          this.store.recordStepExecution({
            workflowRunId,
            stepIndex: run.currentStepIndex,
            kind: step.kind,
            status: "waiting_handoff",
            inputPayload: goal,
            outputPayload: {
              handoffId: issuedHandoff.record.handoffId,
              generation: issuedHandoff.record.generation,
            },
            llmCalls: 0,
            startedAt: nowMs,
            endedAt: nowMs,
          });

          const waitingRun = this.store.updateRunProgress({
            workflowRunId,
            expectedStateSeq: run.stateSeq,
            status: "WAITING_HANDOFF",
            completedSteps: run.completedSteps,
            currentStepIndex: run.currentStepIndex,
            state,
            taint: nextTaint,
            authorityCeiling: nextCeiling,
            nowMs,
          });
          return { waiting: waitingRun, issued: issuedHandoff };
        });

        return {
          run: waiting,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
          pendingHandoff: {
            handoffId: issued.record.handoffId,
            generation: issued.record.generation,
            kind: step.kind,
            rawToken: issued.rawToken,
          },
        };
      }

      let nextStepIndex = run.currentStepIndex + 1;
      let stepOutput: unknown = null;
      let skippedCount = 0;
      let pendingApprovalReq: WorkflowApprovalRequest | undefined;

      try {
        if (step.kind === "check") {
          const passed = evaluatePredicate(state, step.predicate);
          stepOutput = { passed };
          if (step.outputKey) {
            state[step.outputKey] = passed;
          }
          if (!passed) {
            const failed = runInImmediateSavepoint(this.store.db, "wf_chk_fail", () => {
              this.store.recordStepExecution({
                workflowRunId,
                stepIndex: run.currentStepIndex,
                kind: step.kind,
                status: "failed",
                inputPayload: step.predicate,
                outputPayload: stepOutput,
                llmCalls: 0,
                startedAt: nowMs,
                endedAt: nowMs,
              });
              return this.store.updateRunProgress({
                workflowRunId,
                expectedStateSeq: run.stateSeq,
                status: "FAILED",
                completedSteps: run.completedSteps,
                currentStepIndex: run.currentStepIndex,
                state,
                taint: nextTaint,
                authorityCeiling: nextCeiling,
                nowMs,
              });
            });
            return {
              run: failed,
              totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
              failureCode: "E_WORKFLOW_CHECK_FAILED",
            };
          }
        } else if (step.kind === "file") {
          assertSafeScratchRelativePath(step.relPath);
          const actionClass: P45ActionClass = step.mode === "read" ? "read_local" : "write_scoped";
          const policyCheck = this.evaluatePolicyAndCeiling({
            botId: run.botId,
            workflowRunId,
            stepIndex: run.currentStepIndex,
            tool: `workflow.file.${step.mode}`,
            actionClass,
            reversible: true,
            target: step.relPath,
            payload: { relPath: step.relPath, mode: step.mode },
            taint: nextTaint,
            authorityCeiling: nextCeiling,
            policyEpoch: run.policyEpoch,
          });
          if (!policyCheck.allowed) {
            pendingApprovalReq = policyCheck.approvalReq;
            throw new Error(policyCheck.code);
          }
          if (step.mode === "read") {
            const rawContent = await this.files.readFile(run.botId, step.relPath);
            const bounded = capValueForHandoff(rawContent, P45_WORKFLOW_LIMITS.handedInputMaxBytes);
            state[step.outputKey] = bounded.capped;
            stepOutput = { bytes: bounded.bytes, truncated: bounded.truncated };
          } else {
            const val = step.contentFromStateKey ? state[step.contentFromStateKey] : "";
            const content = typeof val === "string" ? val : JSON.stringify(val ?? "");
            await this.files.writeFile(run.botId, step.relPath, content);
            state[step.outputKey] = { written: true, bytes: Buffer.byteLength(content, "utf8") };
            stepOutput = state[step.outputKey];
          }
        } else if (step.kind === "tabular_query") {
          const source = state[step.sourceStateKey];
          const queryResult = executeBoundedTabularQuery({
            format: step.inputFormat,
            source,
            sql: step.sql,
            maxRows: step.maxRows,
            maxOutputBytes: step.maxOutputBytes,
          });
          state[step.outputKey] = queryResult;
          stepOutput = {
            rowCount: queryResult.rowCount,
            outputBytes: queryResult.outputBytes,
            truncated: queryResult.truncated,
          };
        } else if (step.kind === "connector_read") {
          const serverVerifiedReadOnly =
            this.connectors.isVerifiedReadOnly?.(run.botId, step.connectorId) === true;
          const actionClass: P45ActionClass = serverVerifiedReadOnly
            ? "read_remote_verified"
            : "read_remote";
          const policyCheck = this.evaluatePolicyAndCeiling({
            botId: run.botId,
            workflowRunId,
            stepIndex: run.currentStepIndex,
            tool: `connector.${step.connectorId}.${step.operation}`,
            actionClass,
            reversible: true,
            target: step.connectorId,
            payload: step.params,
            taint: nextTaint,
            authorityCeiling: nextCeiling,
            policyEpoch: run.policyEpoch,
          });
          if (!policyCheck.allowed) {
            pendingApprovalReq = policyCheck.approvalReq;
            throw new Error(policyCheck.code);
          }
          const readResult = await this.connectors.read({
            botId: run.botId,
            connectorId: step.connectorId,
            operation: step.operation,
            params: step.params,
          });
          if (readResult.trustedOrigin !== true) {
            nextTaint = 1;
            nextCeiling = Math.min(nextCeiling, 1);
          }
          const bounded = capValueForHandoff(
            readResult.data,
            P45_WORKFLOW_LIMITS.handedInputMaxBytes,
          );
          state[step.outputKey] = bounded.capped;
          stepOutput = {
            bytes: bounded.bytes,
            truncated: bounded.truncated,
            taint: nextTaint,
          };
        } else if (step.kind === "decide_rule") {
          const matched = evaluatePredicate(state, step.predicate);
          nextStepIndex = matched ? step.thenNextIndex : step.elseNextIndex;
          for (
            let skippedIdx = run.currentStepIndex + 1;
            skippedIdx < nextStepIndex;
            skippedIdx += 1
          ) {
            const skippedStep = def.steps[skippedIdx];
            if (!skippedStep) {
              throw new Error("E_WORKFLOW_STEP_OUT_OF_RANGE");
            }
            if (skippedStep.kind === "check") {
              throw new Error("E_WORKFLOW_CANNOT_SKIP_CHECK");
            }
            skippedCount += 1;
          }
          stepOutput = { matched, nextStepIndex, skippedCount };
        } else if (step.kind === "code") {
          assertSafeScratchRelativePath(step.scratchSubdir);
          if (!this.allowedCodeCommands.has(step.command)) {
            throw new Error("E_WF_COMMAND_NOT_ALLOWED");
          }
          const policyCheck = this.evaluatePolicyAndCeiling({
            botId: run.botId,
            workflowRunId,
            stepIndex: run.currentStepIndex,
            tool: `workflow.code.${step.command}`,
            actionClass: "write_scoped",
            reversible: false,
            target: step.scratchSubdir,
            payload: { command: step.command, args: step.args },
            taint: nextTaint,
            authorityCeiling: nextCeiling,
            policyEpoch: run.policyEpoch,
          });
          if (!policyCheck.allowed) {
            pendingApprovalReq = policyCheck.approvalReq;
            throw new Error(policyCheck.code);
          }
          const execResult = await this.codeExec.run({
            botId: run.botId,
            scratchSubdir: step.scratchSubdir,
            command: step.command,
            args: step.args,
            shell: false,
          });
          if (execResult.exitCode !== 0) {
            throw new Error(`E_WF_CODE_EXIT_${execResult.exitCode}`);
          }
          const bounded = capValueForHandoff(
            execResult.stdout,
            P45_WORKFLOW_LIMITS.handedInputMaxBytes,
          );
          state[step.outputKey] = bounded.capped;
          stepOutput = { exitCode: execResult.exitCode, bytes: bounded.bytes };
        }
      } catch (error) {
        const code = error instanceof Error ? error.message : "E_WORKFLOW_STEP_FAILED";
        const failed = runInImmediateSavepoint(this.store.db, "wf_step_err", () => {
          this.store.recordStepExecution({
            workflowRunId,
            stepIndex: run.currentStepIndex,
            kind: step.kind,
            status: "failed",
            inputPayload: { stepName: step.stepName },
            outputPayload: { error: code },
            llmCalls: 0,
            startedAt: nowMs,
            endedAt: nowMs,
          });
          return this.store.updateRunProgress({
            workflowRunId,
            expectedStateSeq: run.stateSeq,
            status: code.startsWith("E_POLICY_ASK") ? "NEEDS_YOU" : "FAILED",
            completedSteps: run.completedSteps,
            currentStepIndex: run.currentStepIndex,
            state,
            taint: nextTaint,
            authorityCeiling: nextCeiling,
            nowMs,
          });
        });
        if (pendingApprovalReq) {
          this.onApprovalNeeded?.(pendingApprovalReq);
        }
        return {
          run: failed,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
          failureCode: code,
        };
      }

      const nextCompleted = run.completedSteps + 1 + skippedCount;
      const reachedEnd = nextStepIndex >= def.steps.length;
      const nextStatus =
        reachedEnd && nextCompleted === def.steps.length
          ? "SUCCEEDED"
          : reachedEnd
            ? "FAILED"
            : "RUNNING";

      const progressed = runInImmediateSavepoint(this.store.db, "wf_step_ok", () => {
        if (step.kind === "decide_rule") {
          for (
            let skippedIdx = run.currentStepIndex + 1;
            skippedIdx < nextStepIndex;
            skippedIdx += 1
          ) {
            const skippedStep = def.steps[skippedIdx];
            if (skippedStep) {
              this.store.recordStepExecution({
                workflowRunId,
                stepIndex: skippedIdx,
                kind: skippedStep.kind,
                status: "skipped",
                inputPayload: { skippedBy: step.stepName },
                outputPayload: { skipped: true },
                llmCalls: 0,
                startedAt: nowMs,
                endedAt: nowMs,
              });
            }
          }
        }
        this.store.recordStepExecution({
          workflowRunId,
          stepIndex: run.currentStepIndex,
          kind: step.kind,
          status: "succeeded",
          inputPayload: { stepName: step.stepName },
          outputPayload: stepOutput,
          llmCalls: 0,
          startedAt: nowMs,
          endedAt: nowMs,
        });
        return this.store.updateRunProgress({
          workflowRunId,
          expectedStateSeq: run.stateSeq,
          status: nextStatus,
          completedSteps: nextCompleted,
          currentStepIndex: nextStepIndex,
          state,
          taint: nextTaint,
          authorityCeiling: nextCeiling,
          nowMs,
        });
      });

      if (reachedEnd) {
        return {
          run: progressed,
          totalLlmCalls: this.store.getTotalLlmCalls(workflowRunId),
          ...(nextStatus === "FAILED" ? { failureCode: "E_WORKFLOW_INCOMPLETE_STEPS" } : {}),
        };
      }
    }
  }
}
