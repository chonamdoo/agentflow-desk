import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { isTable } from "drizzle-orm";
import { getTableConfig, sqliteTable, text } from "drizzle-orm/sqlite-core";
import { describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";

const FORBIDDEN_TOKENS = [
  "abort",
  "cancel",
  "pause",
  "hold",
  "card_state",
  "approval_answer",
  "desired",
] as const;

interface AllowlistedColumn {
  table: string;
  column: string;
  reason: string;
}

const LEGACY_ALLOWLIST: ReadonlyArray<AllowlistedColumn> = [
  {
    table: "automation_schedules",
    column: "paused",
    reason:
      "Pre-existing CodeDen automation schedule pause toggle (migration 20261107130421_automations); feature-flagged off and unrelated to af runs",
  },
];

interface SchemaViolation {
  source: string;
  kind: "table" | "column";
  table: string;
  name: string;
  token: string;
}

interface DiscoveredTable {
  source: string;
  table: string;
  columns: string[];
}

function matchForbiddenToken(identifier: string): string | null {
  const lower = identifier.toLowerCase();
  for (const token of FORBIDDEN_TOKENS) {
    if (lower.includes(token)) {
      return token;
    }
  }
  return null;
}

function isAllowlistedColumn(
  table: string,
  column: string,
  allowlist: ReadonlyArray<AllowlistedColumn>,
): boolean {
  return allowlist.some((entry) => entry.table === table && entry.column === column);
}

function collectViolationsFromTables(
  tables: ReadonlyArray<DiscoveredTable>,
  allowlist: ReadonlyArray<AllowlistedColumn>,
): SchemaViolation[] {
  const violations: SchemaViolation[] = [];
  for (const entry of tables) {
    const tableToken = matchForbiddenToken(entry.table);
    if (tableToken !== null) {
      violations.push({
        source: entry.source,
        kind: "table",
        table: entry.table,
        name: entry.table,
        token: tableToken,
      });
    }
    for (const column of entry.columns) {
      const columnToken = matchForbiddenToken(column);
      if (columnToken !== null && !isAllowlistedColumn(entry.table, column, allowlist)) {
        violations.push({
          source: entry.source,
          kind: "column",
          table: entry.table,
          name: column,
          token: columnToken,
        });
      }
    }
  }
  return violations;
}

function stripSqlComments(sql: string): string {
  return sql.replace(/\/\*[\s\S]*?\*\//g, "").replace(/--[^\r\n]*/g, "");
}

function unquoteIdentifier(raw: string): string {
  const trimmed = raw.trim();
  if (
    (trimmed.startsWith("`") && trimmed.endsWith("`")) ||
    (trimmed.startsWith('"') && trimmed.endsWith('"')) ||
    (trimmed.startsWith("[") && trimmed.endsWith("]"))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function splitTopLevelCommas(body: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let quote: string | null = null;
  let start = 0;

  for (let i = 0; i < body.length; i += 1) {
    const ch = body[i];
    if (ch === undefined) continue;
    if (quote !== null) {
      if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") {
      quote = ch;
      continue;
    }
    if (ch === "(") {
      depth += 1;
      continue;
    }
    if (ch === ")") {
      depth = Math.max(0, depth - 1);
      continue;
    }
    if (ch === "," && depth === 0) {
      parts.push(body.slice(start, i));
      start = i + 1;
    }
  }
  parts.push(body.slice(start));
  return parts;
}

function extractBalancedParenBody(text: string, openParenIdx: number): string {
  let depth = 0;
  let quote: string | null = null;
  for (let i = openParenIdx; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === undefined) continue;
    if (quote !== null) {
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") {
      quote = ch;
      continue;
    }
    if (ch === "(") depth += 1;
    if (ch === ")") {
      depth -= 1;
      if (depth === 0) {
        return text.slice(openParenIdx + 1, i);
      }
    }
  }
  return text.slice(openParenIdx + 1);
}

function parseTablesFromSql(sqlContent: string, source: string): DiscoveredTable[] {
  const cleaned = stripSqlComments(sqlContent);
  const discovered: DiscoveredTable[] = [];

  const createTableRegex =
    /CREATE\s+(?:VIRTUAL\s+)?TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)\s*(?:USING\s+[A-Za-z0-9_]+)?\s*\(/gi;
  for (const match of cleaned.matchAll(createTableRegex)) {
    const rawName = match[1];
    const matchIndex = match.index;
    if (!rawName || matchIndex === undefined) continue;
    const openParenIdx = cleaned.indexOf("(", matchIndex + match[0].length - 1);
    if (openParenIdx < 0) continue;
    const body = extractBalancedParenBody(cleaned, openParenIdx);
    const tableName = unquoteIdentifier(rawName);
    const columns: string[] = [];

    for (const part of splitTopLevelCommas(body)) {
      const trimmed = part.trim();
      if (!trimmed) continue;
      if (/^(CONSTRAINT|PRIMARY|UNIQUE|CHECK|FOREIGN|INDEX|KEY)\b/i.test(trimmed)) continue;
      if (/^(content|content_rowid|tokenize|detail|columnsize)\s*=/i.test(trimmed)) continue;
      const colMatch = trimmed.match(/^(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)/);
      if (colMatch?.[1]) {
        columns.push(unquoteIdentifier(colMatch[1]));
      }
    }

    discovered.push({ source, table: tableName, columns });
  }

  const alterTableRegex =
    /ALTER\s+TABLE\s+(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)\s+ADD\s+(?:COLUMN\s+)?(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)/gi;
  for (const match of cleaned.matchAll(alterTableRegex)) {
    const rawTable = match[1];
    const rawColumn = match[2];
    if (!rawTable || !rawColumn) continue;
    discovered.push({
      source,
      table: unquoteIdentifier(rawTable),
      columns: [unquoteIdentifier(rawColumn)],
    });
  }

  const renameColumnRegex =
    /ALTER\s+TABLE\s+(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)\s+RENAME\s+(?:COLUMN\s+)?(?:`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)\s+TO\s+(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)/gi;
  for (const match of cleaned.matchAll(renameColumnRegex)) {
    const rawTable = match[1];
    const rawNewColumn = match[2];
    if (!rawTable || !rawNewColumn) continue;
    discovered.push({
      source,
      table: unquoteIdentifier(rawTable),
      columns: [unquoteIdentifier(rawNewColumn)],
    });
  }

  const renameTableRegex =
    /ALTER\s+TABLE\s+(?:`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)\s+RENAME\s+TO\s+(`[^`]+`|"[^"]+"|\[[^\]]+\]|[A-Za-z_][A-Za-z0-9_]*)/gi;
  for (const match of cleaned.matchAll(renameTableRegex)) {
    const rawNewTable = match[1];
    if (!rawNewTable) continue;
    discovered.push({
      source,
      table: unquoteIdentifier(rawNewTable),
      columns: [],
    });
  }

  return discovered;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function isDrizzleSqliteTable(value: unknown): value is Parameters<typeof getTableConfig>[0] {
  return isTable(value);
}

async function discoverDrizzleSchemaTables(dbDir: string): Promise<DiscoveredTable[]> {
  const schemaFiles = readdirSync(dbDir)
    .filter((file) => /^schema.*\.ts$/.test(file))
    .sort((a, b) => {
      if (a === "schema.ts") return 1;
      if (b === "schema.ts") return -1;
      return a.localeCompare(b);
    });

  const seenTables = new Set<object>();
  const tables: DiscoveredTable[] = [];
  for (const file of schemaFiles) {
    const fullPath = join(dbDir, file);
    const mod: unknown = await import(pathToFileURL(fullPath).href);
    if (!isRecord(mod)) continue;
    for (const exportedValue of Object.values(mod)) {
      if (!isDrizzleSqliteTable(exportedValue)) continue;
      if (seenTables.has(exportedValue)) continue;
      seenTables.add(exportedValue);
      const cfg = getTableConfig(exportedValue);
      tables.push({
        source: `src/db/${file}`,
        table: cfg.name,
        columns: cfg.columns.map((col) => col.name),
      });
    }
  }
  return tables;
}

function stripTsComments(source: string): string {
  let out = "";
  let quote: string | null = null;
  let inLineComment = false;
  let inBlockComment = false;

  for (let i = 0; i < source.length; i += 1) {
    const ch = source[i];
    const next = source[i + 1];
    if (ch === undefined) continue;

    if (inLineComment) {
      if (ch === "\n") {
        inLineComment = false;
        out += ch;
      }
      continue;
    }
    if (inBlockComment) {
      if (ch === "*" && next === "/") {
        inBlockComment = false;
        i += 1;
      }
      continue;
    }
    if (quote !== null) {
      out += ch;
      if (ch === "\\" && next !== undefined) {
        out += next;
        i += 1;
        continue;
      }
      if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      quote = ch;
      out += ch;
      continue;
    }
    if (ch === "/" && next === "/") {
      inLineComment = true;
      i += 1;
      continue;
    }
    if (ch === "/" && next === "*") {
      inBlockComment = true;
      i += 1;
      continue;
    }
    out += ch;
  }
  return out;
}

function scanRawTsSchemaFiles(dbDir: string): DiscoveredTable[] {
  const tsFiles = readdirSync(dbDir)
    .filter((file) => file.endsWith(".ts"))
    .sort();

  const discovered: DiscoveredTable[] = [];
  const tableCallRegex = /sqliteTable\(\s*["']([^"']+)["']\s*,\s*\{/g;
  const colRegex = /([A-Za-z_][A-Za-z0-9_]*)\s*:\s*[^,\n]+?\(\s*["']([^"']+)["']/g;

  for (const file of tsFiles) {
    const rawContent = readFileSync(join(dbDir, file), "utf8");
    const content = stripTsComments(rawContent);
    for (const match of content.matchAll(tableCallRegex)) {
      const tableName = match[1];
      const startIdx = match.index;
      if (!tableName || startIdx === undefined) continue;
      const braceIdx = content.indexOf("{", startIdx);
      if (braceIdx < 0) continue;
      const openIdx = content.indexOf("(", startIdx);
      const body = extractBalancedParenBody(content, openIdx);
      const columns: string[] = [];
      for (const colMatch of body.matchAll(colRegex)) {
        if (colMatch[1]) columns.push(colMatch[1]);
        if (colMatch[2]) columns.push(colMatch[2]);
      }
      discovered.push({
        source: `src/db/${file}:raw`,
        table: tableName,
        columns: [...new Set(columns)],
      });
    }
  }

  return discovered;
}

function collectSqlMigrationFiles(drizzleDir: string): string[] {
  const result: string[] = [];
  for (const entry of readdirSync(drizzleDir, { withFileTypes: true })) {
    const full = join(drizzleDir, entry.name);
    if (entry.isDirectory()) {
      result.push(...collectSqlMigrationFiles(full));
    } else if (entry.isFile() && entry.name.endsWith(".sql")) {
      result.push(full);
    }
  }
  return result.sort();
}

function inspectMigratedLiveSqliteSchema(): DiscoveredTable[] {
  const database = openDatabase(":memory:");
  try {
    const tableRows = database.client
      .prepare(
        "SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name",
      )
      .all() as Array<{ name: string }>;

    return tableRows.map((row) => {
      const pragmaRows = database.client
        .prepare(`PRAGMA table_info("${row.name}")`)
        .all() as Array<{
        name: string;
      }>;
      return {
        source: "sqlite:migrated",
        table: row.name,
        columns: pragmaRows.map((col) => col.name),
      };
    });
  } finally {
    database.close();
  }
}

describe("server DB schema forbidden names guard (CONTRACTS.md §9)", () => {
  const serverRoot = resolve(import.meta.dirname, "..");
  const dbDir = join(serverRoot, "src/db");
  const drizzleDir = join(serverRoot, "drizzle");

  it("has zero unallowlisted forbidden table/column names in src/db/schema*.ts", async () => {
    const drizzleTables = await discoverDrizzleSchemaTables(dbDir);
    const rawTables = scanRawTsSchemaFiles(dbDir);
    const allTables = [...drizzleTables, ...rawTables];

    expect(drizzleTables.length).toBeGreaterThan(0);
    const violations = collectViolationsFromTables(allTables, LEGACY_ALLOWLIST);
    expect(violations).toEqual([]);

    for (const allowed of LEGACY_ALLOWLIST) {
      expect(allowed.reason.trim().length).toBeGreaterThan(10);
      expect(
        drizzleTables.some((t) => t.table === allowed.table && t.columns.includes(allowed.column)),
      ).toBe(true);
    }
  });

  it("has zero unallowlisted forbidden table/column names in drizzle/**/*.sql and live migrated SQLite", () => {
    const sqlFiles = collectSqlMigrationFiles(drizzleDir);
    expect(sqlFiles.length).toBeGreaterThan(0);

    const sqlTables: DiscoveredTable[] = [];
    for (const file of sqlFiles) {
      const relative = file.slice(serverRoot.length + 1);
      sqlTables.push(...parseTablesFromSql(readFileSync(file, "utf8"), relative));
    }

    const migratedTables = inspectMigratedLiveSqliteSchema();
    expect(migratedTables.length).toBeGreaterThan(0);

    const violations = collectViolationsFromTables(
      [...sqlTables, ...migratedTables],
      LEGACY_ALLOWLIST,
    );
    expect(violations).toEqual([]);
  });

  it("fails immediately if legacy allowlist is emptied (proves scanner catches real violations)", async () => {
    const drizzleTables = await discoverDrizzleSchemaTables(dbDir);
    const withoutAllowlist = collectViolationsFromTables(drizzleTables, []);
    expect(withoutAllowlist).toEqual([
      {
        source: "src/db/schema-automations.ts",
        kind: "column",
        table: "automation_schedules",
        name: "paused",
        token: "pause",
      },
    ]);
  });

  it("rejects any new table or column containing abort/cancel/pause/hold/card_state/approval_answer/desired", () => {
    for (const token of FORBIDDEN_TOKENS) {
      const fakeTable = sqliteTable(`af_${token}_items`, {
        id: text("id").primaryKey(),
      });
      const fakeColTable = sqliteTable("sessions", {
        id: text("id").primaryKey(),
        extra: text(`${token}_value`),
      });

      const tsViolations = collectViolationsFromTables(
        [
          {
            source: "synthetic.ts",
            table: getTableConfig(fakeTable).name,
            columns: getTableConfig(fakeTable).columns.map((c) => c.name),
          },
          {
            source: "synthetic.ts",
            table: getTableConfig(fakeColTable).name,
            columns: getTableConfig(fakeColTable).columns.map((c) => c.name),
          },
        ],
        LEGACY_ALLOWLIST,
      );
      expect(tsViolations.length).toBe(2);

      const sqlText = `
        CREATE TABLE \`run_${token}s\` (\`id\` text PRIMARY KEY);
        ALTER TABLE \`sessions\` ADD \`col_${token}\` integer DEFAULT 0;
      `;
      const sqlViolations = collectViolationsFromTables(
        parseTablesFromSql(sqlText, "synthetic.sql"),
        LEGACY_ALLOWLIST,
      );
      expect(sqlViolations.length).toBe(2);
    }
  });
});
