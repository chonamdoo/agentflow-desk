import { createHash } from "node:crypto";
import { badRequest, ServiceError } from "../errors";

export const DEFAULT_SPLIT_MAX_LOC = 1_500;
export const DEFAULT_SPLIT_MAX_FILES = 25;
export const MAX_NUMSTAT_BYTES = 4 * 1024 * 1024;
export const MAX_FILE_CONTENTS_TOTAL_BYTES = 16 * 1024 * 1024;

export type DiffRiskCategory =
  | "af_ledger_or_control"
  | "db_migration"
  | "path_anomaly"
  | "security_boundary"
  | "supply_chain_or_ci"
  | "test_or_gate_surface";

export type DiffDependencyEdgeKind = "changed_internal" | "repo_internal" | "external";
export type DiffSplitReason = "loc_exceeded" | "files_exceeded";

export interface NumstatFileEntry {
  readonly path: string;
  readonly previousPath?: string;
  readonly added: number;
  readonly deleted: number;
  readonly totalLoc: number;
  readonly isBinary: boolean;
}

export interface DiffWalkthroughNode {
  readonly path: string;
  readonly previousPath?: string;
  readonly scope: string;
  readonly added: number;
  readonly deleted: number;
  readonly totalLoc: number;
  readonly isBinary: boolean;
  readonly riskCategories: readonly DiffRiskCategory[];
  readonly isHighRisk: boolean;
  readonly inDegree: number;
  readonly outDegree: number;
}

export interface DiffDependencyEdge {
  readonly from: string;
  readonly to: string;
  readonly specifier: string;
  readonly kind: DiffDependencyEdgeKind;
}

export interface DiffWalkthroughCluster {
  readonly id: string;
  readonly scope: string;
  readonly files: readonly string[];
  readonly totalLoc: number;
  readonly isHighRisk: boolean;
}

export interface DiffSplitAdvisory {
  readonly recommended: boolean;
  readonly reasons: readonly DiffSplitReason[];
  readonly totalLoc: number;
  readonly fileCount: number;
  readonly maxLocThreshold: number;
  readonly maxFilesThreshold: number;
  readonly suggestedClusters: readonly DiffWalkthroughCluster[];
}

export interface DiffWalkthroughResult {
  readonly schema: "afdesk-diff-walkthrough/1";
  readonly summary: {
    readonly fileCount: number;
    readonly totalAdded: number;
    readonly totalDeleted: number;
    readonly totalLoc: number;
    readonly binaryFileCount: number;
    readonly highRiskFileCount: number;
    readonly internalEdgeCount: number;
    readonly externalEdgeCount: number;
  };
  readonly splitAdvisory: DiffSplitAdvisory;
  readonly riskSummary: Readonly<Record<DiffRiskCategory, number>>;
  readonly highRiskFiles: readonly string[];
  readonly nodes: readonly DiffWalkthroughNode[];
  readonly edges: readonly DiffDependencyEdge[];
  readonly graphDigest: string;
}

export interface BuildDiffWalkthroughInput {
  readonly numstat: string;
  readonly fileContents?: ReadonlyMap<string, string> | Readonly<Record<string, string>>;
  readonly knownRepoFiles?: readonly string[];
  readonly maxLocThreshold?: number;
  readonly maxFilesThreshold?: number;
}

const AF_LEDGER_PATH_RE =
  /(?:^|\/)\.?agent-flow(?:\/|$)|(?:^|\/)(?:ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|tools\.lock\.json|run\.lock)$/i;
const SECURITY_BOUNDARY_PATH_RE =
  /(?:^|[/_.-])(?:auth|authn|authz|oauth|secret|secrets|vault|crypto|crypt|cipher|apikey|api-key|private-key|token|tokens|permission|permissions|security|cert|certs|ssrf|credentials?)(?:$|[/_.-])|(?:^|\/)afdesk-flags\.ts$|(?:^|\/)\.env(?:\.|$)/i;
const SUPPLY_CHAIN_PATH_RE =
  /(?:^|\/)(?:\.git|\.github|\.husky|\.claude)(?:\/|$)|(?:^|\/)(?:\.gitmodules|build\.rs|pnpm-workspace\.yaml|package\.json|pnpm-lock\.yaml|package-lock\.json|yarn\.lock|bun\.lockb|cargo\.toml|cargo\.lock|pyproject\.toml|uv\.lock|\.npmrc|\.yarnrc(?:\.ya?ml)?|dockerfile|makefile|agents\.md|claude\.md)$/i;
const DB_MIGRATION_PATH_RE =
  /(?:^|\/)(?:migrations?|drizzle|prisma\/migrations|alembic)(?:\/|$)|(?:^|\/)schema(?:[-_.][^/]*)?\.(?:ts|sql)$|\.sql$/i;
const TEST_OR_GATE_PATH_RE =
  /(?:^|\/)(?:tests?|__tests__)(?:\/|$)|(?:\.test|\.spec|_test)\.[A-Za-z0-9]+$|(?:^|\/)test_[^/]+\.py$|(?:^|\/)(?:biome\.json|tsconfig[^/]*\.json|vitest\.config\.[^/]+|lint-af-boundaries\.mjs|lint-diff\.sh)$/i;
const PATH_TRAVERSAL_RE = /(?:^|\/)\.\.(?:\/|$)/;
const ABSOLUTE_OR_HOME_PATH_RE = /^(?:\/|~|[A-Za-z]:\/)/;
const NON_NEGATIVE_INT_RE = /^\d+$/;
const RUST_IDENT_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;
const RUST_STD_CRATES = new Set(["std", "core", "alloc", "proc_macro"]);
const JS_TS_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);
const JS_TS_SUFFIXES = [
  ".ts",
  ".tsx",
  ".mts",
  ".cts",
  ".js",
  ".jsx",
  ".mjs",
  ".cjs",
  "/index.ts",
  "/index.tsx",
  "/index.mts",
  "/index.js",
  "/index.jsx",
  "/index.mjs",
];
const JS_REGEX_PRECEDERS = new Set(["=", "(", "[", ",", ":", ";", "!", "&", "|", "?", "{", "}"]);

function cmp(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function hasUnsafeControlOrBidi(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const c = value.charCodeAt(i);
    if (
      c < 32 ||
      (c >= 127 && c <= 159) ||
      c === 0x061c ||
      (c >= 0x202a && c <= 0x202e) ||
      (c >= 0x2066 && c <= 0x2069) ||
      c === 0x200e ||
      c === 0x200f
    ) {
      return true;
    }
  }
  return false;
}

function unquoteGitPath(raw: string): string {
  if (raw.length < 2 || !raw.startsWith('"') || !raw.endsWith('"')) return raw;
  const inner = raw.slice(1, -1);
  const bytes: number[] = [];
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (ch !== "\\") {
      bytes.push(...Buffer.from(ch ?? "", "utf8"));
      continue;
    }
    const next = inner[i + 1];
    if (next === undefined) {
      bytes.push(92);
      break;
    }
    if (next >= "0" && next <= "7" && /^[0-7]{3}$/.test(inner.slice(i + 1, i + 4))) {
      bytes.push(Number.parseInt(inner.slice(i + 1, i + 4), 8));
      i += 3;
      continue;
    }
    i += 1;
    const esc: Record<string, number> = {
      a: 7,
      b: 8,
      t: 9,
      n: 10,
      v: 11,
      f: 12,
      r: 13,
      '"': 34,
      "\\": 92,
    };
    if (esc[next] !== undefined) bytes.push(esc[next]);
    else bytes.push(...Buffer.from(next, "utf8"));
  }
  return Buffer.from(bytes).toString("utf8");
}

function normalizePosix(raw: string): string {
  let out = raw.replace(/\\/g, "/");
  while (out.startsWith("./")) out = out.slice(2);
  return out.replace(/\/{2,}/g, "/");
}

function findUnquoted(text: string, needle: string): number {
  let inQuotes = false;
  for (let i = 0; i <= text.length - needle.length; i += 1) {
    const ch = text[i];
    if (ch === "\\" && inQuotes) {
      i += 1;
      continue;
    }
    if (ch === '"') {
      inQuotes = !inQuotes;
      continue;
    }
    if (!inQuotes && text.startsWith(needle, i)) return i;
  }
  return -1;
}

function parseRenamePath(rawSegment: string): {
  readonly path: string;
  readonly previousPath?: string;
} {
  const trimmed = rawSegment.trim();
  const topArrow = findUnquoted(trimmed, " => ");
  if (topArrow >= 0 && findUnquoted(trimmed, "{") < 0) {
    return {
      previousPath: normalizePosix(unquoteGitPath(trimmed.slice(0, topArrow).trim())),
      path: normalizePosix(unquoteGitPath(trimmed.slice(topArrow + 4).trim())),
    };
  }
  const unquoted = unquoteGitPath(trimmed);
  const braceStart = unquoted.indexOf("{");
  const braceEnd = braceStart >= 0 ? unquoted.indexOf("}", braceStart + 1) : -1;
  if (braceStart >= 0 && braceEnd > braceStart) {
    const inside = unquoted.slice(braceStart + 1, braceEnd);
    const arrow = inside.indexOf(" => ");
    if (arrow >= 0) {
      const prefix = unquoted.slice(0, braceStart);
      const suffix = unquoted.slice(braceEnd + 1);
      return {
        previousPath: normalizePosix(`${prefix}${inside.slice(0, arrow)}${suffix}`),
        path: normalizePosix(`${prefix}${inside.slice(arrow + 4)}${suffix}`),
      };
    }
  }
  return { path: normalizePosix(unquoted) };
}

export function parseGitDiffNumstat(numstat: string): readonly NumstatFileEntry[] {
  if (typeof numstat !== "string")
    throw badRequest("numstat must be a string", "invalid_numstat_input");
  if (Buffer.byteLength(numstat, "utf8") > MAX_NUMSTAT_BYTES) {
    throw new ServiceError(413, "walkthrough_payload_too_large", "numstat exceeds maximum size");
  }
  const byPath = new Map<
    string,
    { added: number; deleted: number; isBinary: boolean; previousPath?: string }
  >();
  const lines = numstat.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (!line || line.trim().length === 0) continue;
    const t1 = line.indexOf("\t");
    const t2 = t1 >= 0 ? line.indexOf("\t", t1 + 1) : -1;
    if (t1 < 0 || t2 < 0)
      throw badRequest(`Malformed git diff --numstat line ${i + 1}`, "invalid_numstat_line");
    const aRaw = line.slice(0, t1).trim();
    const dRaw = line.slice(t1 + 1, t2).trim();
    const pRaw = line.slice(t2 + 1);
    if (pRaw.trim().length === 0)
      throw badRequest(`Missing path at line ${i + 1}`, "invalid_numstat_line");
    let added = 0;
    let deleted = 0;
    let isBinary = false;
    if (aRaw === "-" && dRaw === "-") {
      isBinary = true;
    } else if (NON_NEGATIVE_INT_RE.test(aRaw) && NON_NEGATIVE_INT_RE.test(dRaw)) {
      added = Number(aRaw);
      deleted = Number(dRaw);
      if (!Number.isSafeInteger(added) || !Number.isSafeInteger(deleted)) {
        throw badRequest(`Numeric overflow at line ${i + 1}`, "invalid_numstat_line");
      }
    } else {
      throw badRequest(`Invalid counts at line ${i + 1}`, "invalid_numstat_line");
    }
    const parsed = parseRenamePath(pRaw);
    if (parsed.path.length === 0)
      throw badRequest(`Empty path at line ${i + 1}`, "invalid_numstat_line");
    const existing = byPath.get(parsed.path);
    if (existing) {
      existing.added += added;
      existing.deleted += deleted;
      existing.isBinary = existing.isBinary || isBinary;
      if (!existing.previousPath && parsed.previousPath)
        existing.previousPath = parsed.previousPath;
    } else {
      byPath.set(parsed.path, {
        added,
        deleted,
        isBinary,
        ...(parsed.previousPath ? { previousPath: parsed.previousPath } : {}),
      });
    }
  }
  return Object.freeze(
    [...byPath.entries()]
      .map(([path, info]) =>
        Object.freeze({
          path,
          ...(info.previousPath ? { previousPath: info.previousPath } : {}),
          added: info.added,
          deleted: info.deleted,
          totalLoc: info.added + info.deleted,
          isBinary: info.isBinary,
        }),
      )
      .sort((a, b) => cmp(a.path, b.path)),
  );
}

export function classifyDiffPathRisk(
  path: string,
  previousPath?: string,
): { readonly riskCategories: readonly DiffRiskCategory[]; readonly isHighRisk: boolean } {
  const categories = new Set<DiffRiskCategory>();
  for (const raw of previousPath ? [path, previousPath] : [path]) {
    const norm = raw.replace(/\\/g, "/");
    if (
      hasUnsafeControlOrBidi(norm) ||
      ABSOLUTE_OR_HOME_PATH_RE.test(norm) ||
      PATH_TRAVERSAL_RE.test(norm)
    ) {
      categories.add("path_anomaly");
    }
    if (AF_LEDGER_PATH_RE.test(norm)) categories.add("af_ledger_or_control");
    if (SECURITY_BOUNDARY_PATH_RE.test(norm)) categories.add("security_boundary");
    if (SUPPLY_CHAIN_PATH_RE.test(norm)) categories.add("supply_chain_or_ci");
    if (DB_MIGRATION_PATH_RE.test(norm)) categories.add("db_migration");
    if (TEST_OR_GATE_PATH_RE.test(norm)) categories.add("test_or_gate_surface");
  }
  const sorted = [...categories].sort(cmp);
  return { riskCategories: Object.freeze(sorted), isHighRisk: sorted.length > 0 };
}

type JsToken = { readonly kind: "id" | "str" | "punct"; readonly value: string };

function tokenizeJsTs(source: string): readonly JsToken[] {
  const tokens: JsToken[] = [];
  const slash = "/";
  const star = "*";
  let i = 0;
  while (i < source.length) {
    const ch = source[i] ?? "";
    const next = source[i + 1] ?? "";
    if (ch <= " ") {
      i += 1;
      continue;
    }
    if (ch === slash && next === slash) {
      const nl = source.indexOf("\n", i + 2);
      i = nl < 0 ? source.length : nl + 1;
      continue;
    }
    if (ch === slash && next === star) {
      const end = source.indexOf(`${star}${slash}`, i + 2);
      i = end < 0 ? source.length : end + 2;
      continue;
    }
    if (ch === "'" || ch === '"') {
      const quote = ch;
      let j = i + 1;
      while (j < source.length && source[j] !== quote) {
        if (source[j] === "\\") j += 2;
        else j += 1;
      }
      tokens.push({ kind: "str", value: source.slice(i + 1, j) });
      i = j + 1;
      continue;
    }
    if (ch === "`") {
      let j = i + 1;
      while (j < source.length && source[j] !== "`") {
        if (source[j] === "\\") j += 2;
        else j += 1;
      }
      tokens.push({ kind: "punct", value: "`" });
      i = j + 1;
      continue;
    }
    const prev = tokens[tokens.length - 1];
    if (
      ch === slash &&
      (!prev ||
        (prev.kind === "punct" && JS_REGEX_PRECEDERS.has(prev.value)) ||
        (prev.kind === "id" && prev.value === "return"))
    ) {
      let j = i + 1;
      let inClass = false;
      while (j < source.length) {
        const c = source[j];
        if (c === "\\") {
          j += 2;
          continue;
        }
        if (c === "[") inClass = true;
        else if (c === "]") inClass = false;
        else if (c === slash && !inClass) break;
        else if (c === "\n") break;
        j += 1;
      }
      i = j + 1;
      while (i < source.length && /[a-z]/i.test(source[i] ?? "")) i += 1;
      tokens.push({ kind: "punct", value: "re" });
      continue;
    }
    if (/[A-Za-z_$]/.test(ch)) {
      let j = i + 1;
      while (j < source.length && /[A-Za-z0-9_$]/.test(source[j] ?? "")) j += 1;
      tokens.push({ kind: "id", value: source.slice(i, j) });
      i = j;
      continue;
    }
    tokens.push({ kind: "punct", value: ch });
    i += 1;
  }
  return tokens;
}

function extractJsTsSpecifiers(source: string): readonly string[] {
  const tokens = tokenizeJsTs(source);
  const specs = new Set<string>();
  for (let i = 0; i < tokens.length; i += 1) {
    const t = tokens[i];
    if (t?.kind !== "id") continue;
    if ((t.value === "require" || t.value === "import") && tokens[i + 1]?.value === "(") {
      const arg = tokens[i + 2];
      if (arg?.kind === "str" && tokens[i + 3]?.value === ")") specs.add(arg.value.trim());
      continue;
    }
    if (t.value === "import" && tokens[i + 1]?.kind === "str") {
      specs.add(tokens[i + 1]?.value.trim() ?? "");
      continue;
    }
    if (t.value === "import" || t.value === "export") {
      let depth = 0;
      for (let j = i + 1; j < Math.min(tokens.length, i + 128); j += 1) {
        const cur = tokens[j];
        if (!cur) break;
        if (cur.kind === "punct") {
          if (cur.value === "{" || cur.value === "(") depth += 1;
          else if (cur.value === "}" || cur.value === ")") depth = Math.max(0, depth - 1);
          else if (cur.value === ";" && depth === 0) break;
        }
        if (
          depth === 0 &&
          cur.kind === "id" &&
          cur.value === "from" &&
          tokens[j + 1]?.kind === "str"
        ) {
          specs.add(tokens[j + 1]?.value.trim() ?? "");
          break;
        }
      }
    }
  }
  specs.delete("");
  return [...specs].sort(cmp);
}

function extOf(path: string): string {
  const base = path.slice(path.lastIndexOf("/") + 1);
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot).toLowerCase() : "";
}

function dirnamePosix(path: string): string {
  const s = path.lastIndexOf("/");
  return s >= 0 ? path.slice(0, s) : "";
}

function joinRel(fromDir: string, rel: string): string | null {
  const stack = fromDir.length > 0 ? fromDir.split("/").filter(Boolean) : [];
  for (const part of rel.replace(/\\/g, "/").split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (stack.length === 0) return null;
      stack.pop();
    } else stack.push(part);
  }
  return stack.join("/");
}

function resolveCandidateList(
  candidates: readonly string[],
  fallbackTo: string,
  fallbackKind: DiffDependencyEdgeKind,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): { readonly to: string; readonly kind: DiffDependencyEdgeKind } {
  for (const c of candidates) if (changedSet.has(c)) return { to: c, kind: "changed_internal" };
  for (const c of candidates) if (knownSet.has(c)) return { to: c, kind: "repo_internal" };
  return { to: fallbackTo, kind: fallbackKind };
}

function resolveJsTsEdge(
  fromPath: string,
  spec: string,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): { readonly to: string; readonly kind: DiffDependencyEdgeKind } {
  if (!spec.startsWith("./") && !spec.startsWith("../") && spec !== "." && spec !== "..") {
    return { to: spec, kind: "external" };
  }
  const base = joinRel(dirnamePosix(fromPath), spec);
  if (!base) return { to: spec, kind: "repo_internal" };
  const candidates = [base];
  const ext = extOf(base);
  if (ext === ".js" || ext === ".jsx" || ext === ".mjs" || ext === ".cjs") {
    const stem = base.slice(0, base.length - ext.length);
    candidates.push(`${stem}.ts`, `${stem}.tsx`, `${stem}.mts`, `${stem}.cts`);
  } else if (ext.length === 0) {
    for (const s of JS_TS_SUFFIXES) candidates.push(`${base}${s}`);
  }
  return resolveCandidateList(candidates, base, "repo_internal", changedSet, knownSet);
}

function stripRustCommentsAndStrings(source: string): string {
  const slash = "/";
  const star = "*";
  const out: string[] = [];
  for (let i = 0; i < source.length; ) {
    const ch = source[i] ?? "";
    const next = source[i + 1] ?? "";
    if (ch === slash && next === slash) {
      const nl = source.indexOf("\n", i + 2);
      i = nl < 0 ? source.length : nl;
      continue;
    }
    if (ch === slash && next === star) {
      const end = source.indexOf(`${star}${slash}`, i + 2);
      i = end < 0 ? source.length : end + 2;
      out.push(" ");
      continue;
    }
    if (ch === '"') {
      let j = i + 1;
      while (j < source.length && source[j] !== '"') j += source[j] === "\\" ? 2 : 1;
      i = j + 1;
      out.push('""');
      continue;
    }
    out.push(ch);
    i += 1;
  }
  return out.join("");
}

function extractRustEdges(
  fromPath: string,
  content: string,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): readonly DiffDependencyEdge[] {
  const clean = stripRustCommentsAndStrings(content);
  const edges: DiffDependencyEdge[] = [];
  const dir = dirnamePosix(fromPath);
  const baseName = fromPath.slice(fromPath.lastIndexOf("/") + 1);
  const isModRoot = baseName === "lib.rs" || baseName === "main.rs" || baseName === "mod.rs";
  const modChildDir = isModRoot
    ? dir
    : `${dir.length > 0 ? `${dir}/` : ""}${baseName.replace(/\.rs$/, "")}`;
  const parentModDir = isModRoot ? dirnamePosix(dir) : dir;
  const srcIdx = fromPath.indexOf("/src/");
  const crateSrc = srcIdx >= 0 ? fromPath.slice(0, srcIdx + 4) : dir;

  const resolveMod = (baseDir: string, seg: string) => {
    const target = baseDir.length > 0 ? `${baseDir}/${seg}` : seg;
    return resolveCandidateList(
      [`${target}.rs`, `${target}/mod.rs`],
      `${target}.rs`,
      "repo_internal",
      changedSet,
      knownSet,
    );
  };

  for (const m of clean.matchAll(/\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/g)) {
    const modName = m[1];
    if (modName) {
      const r = resolveMod(modChildDir, modName);
      edges.push({ from: fromPath, to: r.to, specifier: `mod ${modName}`, kind: r.kind });
    }
  }
  extractRustUseEdges(clean, fromPath, crateSrc, modChildDir, parentModDir, resolveMod, edges);
  return edges;
}

function splitTopLevelCommas(group: string): readonly string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < group.length; i += 1) {
    const ch = group[i];
    if (ch === "{") depth += 1;
    else if (ch === "}") depth = Math.max(0, depth - 1);
    else if (ch === "," && depth === 0) {
      parts.push(group.slice(start, i));
      start = i + 1;
    }
  }
  parts.push(group.slice(start));
  return parts;
}

function extractRustUseEdges(
  clean: string,
  fromPath: string,
  crateSrc: string,
  modChildDir: string,
  parentModDir: string,
  resolveMod: (
    baseDir: string,
    seg: string,
  ) => { readonly to: string; readonly kind: DiffDependencyEdgeKind },
  edges: DiffDependencyEdge[],
): void {
  const useStartRe = /\buse\s+([A-Za-z_][A-Za-z0-9_]*)::/g;
  let match = useStartRe.exec(clean);
  while (match !== null) {
    const root = match[1] ?? "";
    const tailStart = match.index + match[0].length;
    const semiPos = clean.indexOf(";", tailStart);
    if (semiPos === -1) break;
    const tail = clean.slice(tailStart, semiPos).trim();
    if (root === "crate" || root === "self" || root === "super") {
      const targetDir = root === "crate" ? crateSrc : root === "self" ? modChildDir : parentModDir;
      const items =
        tail.startsWith("{") && tail.endsWith("}")
          ? splitTopLevelCommas(tail.slice(1, -1))
          : [tail];
      for (const rawItem of items) {
        const cleaned =
          rawItem
            .trim()
            .split(/\s+as\s+/)[0]
            ?.trim() ?? "";
        const seg = cleaned.split("::")[0]?.trim() ?? "";
        if (!RUST_IDENT_RE.test(seg) || seg === "self" || seg === "super") continue;
        const r = resolveMod(targetDir, seg);
        edges.push({ from: fromPath, to: r.to, specifier: `${root}::${seg}`, kind: r.kind });
      }
    } else if (RUST_IDENT_RE.test(root) && !RUST_STD_CRATES.has(root)) {
      edges.push({ from: fromPath, to: root, specifier: root, kind: "external" });
    }
    useStartRe.lastIndex = semiPos + 1;
    match = useStartRe.exec(clean);
  }
}

function stripPythonLineComment(line: string): string {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i] ?? "";
    if (quote) {
      if (ch === "\\") i += 1;
      else if (ch === quote) quote = null;
    } else if (ch === "'" || ch === '"') {
      quote = ch;
    } else if (ch === "#") {
      return line.slice(0, i);
    }
  }
  return line;
}

function extractPythonEdges(
  fromPath: string,
  content: string,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): readonly DiffDependencyEdge[] {
  const edges: DiffDependencyEdge[] = [];
  const fromDir = dirnamePosix(fromPath);
  for (const rawLine of content.split(/\r?\n/)) {
    const line = stripPythonLineComment(rawLine).trim();
    if (line.length === 0) continue;
    const fromMatch = /^from\s+(\.+[A-Za-z0-9_.]*|[A-Za-z_][A-Za-z0-9_.]*)\s+import\b/.exec(line);
    if (fromMatch?.[1]) {
      const spec = fromMatch[1];
      if (spec.startsWith(".")) {
        let dots = 0;
        while (dots < spec.length && spec[dots] === ".") dots += 1;
        const tail = spec.slice(dots).replace(/\./g, "/");
        const rel = `${"../".repeat(Math.max(0, dots - 1))}${tail}` || ".";
        const base = joinRel(fromDir, rel);
        if (base) {
          const r = resolveCandidateList(
            [`${base}.py`, `${base}/__init__.py`],
            `${base}.py`,
            "repo_internal",
            changedSet,
            knownSet,
          );
          edges.push({ from: fromPath, to: r.to, specifier: spec, kind: r.kind });
        }
      } else {
        const p = spec.replace(/\./g, "/");
        const r = resolveCandidateList(
          [`${p}.py`, `${p}/__init__.py`],
          spec,
          "external",
          changedSet,
          knownSet,
        );
        edges.push({ from: fromPath, to: r.to, specifier: spec, kind: r.kind });
      }
      continue;
    }
    const impMatch = /^import\s+(.+)$/.exec(line);
    if (impMatch?.[1]) {
      for (const part of impMatch[1].split(",")) {
        const mod = part.trim().split(/\s+/)[0]?.trim() ?? "";
        if (!/^[A-Za-z_][A-Za-z0-9_.]*$/.test(mod)) continue;
        const p = mod.replace(/\./g, "/");
        const r = resolveCandidateList(
          [`${p}.py`, `${p}/__init__.py`],
          mod,
          "external",
          changedSet,
          knownSet,
        );
        edges.push({ from: fromPath, to: r.to, specifier: mod, kind: r.kind });
      }
    }
  }
  return edges;
}

function scopeOfPath(filePath: string): string {
  const parts = filePath.split("/").filter(Boolean);
  if (parts.length <= 1) return ".";
  if (parts[0] === "app" && parts.length >= 4 && (parts[1] === "apps" || parts[1] === "packages")) {
    return `${parts[0]}/${parts[1]}/${parts[2]}`;
  }
  if (
    (parts[0] === "crates" || parts[0] === "apps" || parts[0] === "packages") &&
    parts.length >= 2
  ) {
    return `${parts[0]}/${parts[1]}`;
  }
  return parts[0] ?? ".";
}

function buildSuggestedClusters(
  nodes: readonly DiffWalkthroughNode[],
  edges: readonly DiffDependencyEdge[],
): readonly DiffWalkthroughCluster[] {
  const adj = new Map<string, Set<string>>(nodes.map((n) => [n.path, new Set<string>()]));
  for (const e of edges) {
    if (e.kind !== "changed_internal") continue;
    adj.get(e.from)?.add(e.to);
    adj.get(e.to)?.add(e.from);
  }
  const byPath = new Map(nodes.map((n) => [n.path, n]));
  const visited = new Set<string>();
  const isolated = new Map<string, DiffWalkthroughNode[]>();
  const raw: { scope: string; files: readonly string[]; totalLoc: number; isHighRisk: boolean }[] =
    [];

  for (const node of nodes) {
    if (visited.has(node.path)) continue;
    if ((adj.get(node.path)?.size ?? 0) === 0) {
      visited.add(node.path);
      const list = isolated.get(node.scope) ?? [];
      list.push(node);
      isolated.set(node.scope, list);
      continue;
    }
    const comp: string[] = [];
    const queue = [node.path];
    visited.add(node.path);
    while (queue.length > 0) {
      const cur = queue.shift() as string;
      comp.push(cur);
      for (const nxt of [...(adj.get(cur) ?? [])].sort(cmp)) {
        if (!visited.has(nxt)) {
          visited.add(nxt);
          queue.push(nxt);
        }
      }
    }
    comp.sort(cmp);
    const scopeCounts = new Map<string, number>();
    let totalLoc = 0;
    let isHighRisk = false;
    for (const f of comp) {
      const item = byPath.get(f);
      if (!item) continue;
      totalLoc += item.totalLoc;
      if (item.isHighRisk) isHighRisk = true;
      scopeCounts.set(item.scope, (scopeCounts.get(item.scope) ?? 0) + 1);
    }
    const scope =
      [...scopeCounts.entries()].sort((a, b) =>
        b[1] !== a[1] ? b[1] - a[1] : cmp(a[0], b[0]),
      )[0]?.[0] ?? ".";
    raw.push({ scope, files: Object.freeze(comp), totalLoc, isHighRisk });
  }
  for (const [scope, list] of isolated.entries()) {
    raw.push({
      scope,
      files: Object.freeze(list.map((n) => n.path).sort(cmp)),
      totalLoc: list.reduce((s, n) => s + n.totalLoc, 0),
      isHighRisk: list.some((n) => n.isHighRisk),
    });
  }
  raw.sort((a, b) => cmp(a.scope, b.scope) || cmp(a.files[0] ?? "", b.files[0] ?? ""));
  return Object.freeze(
    raw.map((c, idx) => Object.freeze({ id: `cluster-${String(idx + 1).padStart(2, "0")}`, ...c })),
  );
}

export function buildDiffWalkthrough(input: BuildDiffWalkthroughInput): DiffWalkthroughResult {
  if (!input || typeof input !== "object") {
    throw badRequest("Diff walkthrough input must be an object", "invalid_walkthrough_input");
  }
  const validateInt = (val: number | undefined, fallback: number, name: string) => {
    if (val === undefined) return fallback;
    if (!Number.isInteger(val) || val < 1)
      throw badRequest(`${name} must be a positive integer`, "invalid_walkthrough_option");
    return val;
  };
  const maxLocThreshold = validateInt(
    input.maxLocThreshold,
    DEFAULT_SPLIT_MAX_LOC,
    "maxLocThreshold",
  );
  const maxFilesThreshold = validateInt(
    input.maxFilesThreshold,
    DEFAULT_SPLIT_MAX_FILES,
    "maxFilesThreshold",
  );

  const entries = parseGitDiffNumstat(input.numstat);
  const changedSet = new Set(entries.map((e) => e.path));
  const knownSet = new Set<string>(changedSet);
  for (const p of input.knownRepoFiles ?? []) {
    if (typeof p === "string" && p.trim().length > 0) knownSet.add(normalizePosix(p));
  }

  let totalContentBytes = 0;
  const rawEdges: DiffDependencyEdge[] = [];
  const fileContentsMap = input.fileContents instanceof Map ? input.fileContents : null;
  const fileContentsObj =
    input.fileContents && !(input.fileContents instanceof Map)
      ? (input.fileContents as Readonly<Record<string, string>>)
      : null;
  for (const entry of entries) {
    const content = fileContentsMap
      ? fileContentsMap.get(entry.path)
      : fileContentsObj && Object.hasOwn(fileContentsObj, entry.path)
        ? fileContentsObj[entry.path]
        : undefined;
    if (typeof content !== "string" || content.length === 0) continue;
    totalContentBytes += Buffer.byteLength(content, "utf8");
    if (totalContentBytes > MAX_FILE_CONTENTS_TOTAL_BYTES) {
      throw new ServiceError(
        413,
        "walkthrough_payload_too_large",
        "fileContents exceeds maximum total size",
      );
    }
    const ext = extOf(entry.path);
    if (JS_TS_EXTENSIONS.has(ext)) {
      for (const spec of extractJsTsSpecifiers(content)) {
        const r = resolveJsTsEdge(entry.path, spec, changedSet, knownSet);
        rawEdges.push({ from: entry.path, to: r.to, specifier: spec, kind: r.kind });
      }
    } else if (ext === ".rs") {
      for (const edge of extractRustEdges(entry.path, content, changedSet, knownSet)) {
        rawEdges.push(edge);
      }
    } else if (ext === ".py") {
      for (const edge of extractPythonEdges(entry.path, content, changedSet, knownSet)) {
        rawEdges.push(edge);
      }
    }
  }

  const edgeDedup = new Map<string, DiffDependencyEdge>();
  for (const edge of rawEdges) {
    if (edge.from === edge.to && edge.kind === "changed_internal") continue;
    const key = `${edge.from}\0${edge.to}\0${edge.specifier}\0${edge.kind}`;
    if (!edgeDedup.has(key)) edgeDedup.set(key, Object.freeze(edge));
  }
  const edges = Object.freeze(
    [...edgeDedup.values()].sort(
      (a, b) =>
        cmp(a.from, b.from) ||
        cmp(a.to, b.to) ||
        cmp(a.specifier, b.specifier) ||
        cmp(a.kind, b.kind),
    ),
  );

  const distinctPairs = new Set<string>();
  const inDegree = new Map<string, number>();
  const outDegree = new Map<string, number>();
  for (const e of edges) {
    if (e.kind !== "changed_internal") continue;
    const pairKey = `${e.from}\0${e.to}`;
    if (distinctPairs.has(pairKey)) continue;
    distinctPairs.add(pairKey);
    outDegree.set(e.from, (outDegree.get(e.from) ?? 0) + 1);
    inDegree.set(e.to, (inDegree.get(e.to) ?? 0) + 1);
  }

  const riskSummary: Record<DiffRiskCategory, number> = {
    af_ledger_or_control: 0,
    db_migration: 0,
    path_anomaly: 0,
    security_boundary: 0,
    supply_chain_or_ci: 0,
    test_or_gate_surface: 0,
  };
  let totalAdded = 0;
  let totalDeleted = 0;
  let binaryFileCount = 0;
  const highRiskFiles: string[] = [];

  const nodes = Object.freeze(
    entries.map((entry) => {
      totalAdded += entry.added;
      totalDeleted += entry.deleted;
      if (entry.isBinary) binaryFileCount += 1;
      const risk = classifyDiffPathRisk(entry.path, entry.previousPath);
      for (const cat of risk.riskCategories) riskSummary[cat] += 1;
      if (risk.isHighRisk) highRiskFiles.push(entry.path);
      return Object.freeze({
        path: entry.path,
        ...(entry.previousPath ? { previousPath: entry.previousPath } : {}),
        scope: scopeOfPath(entry.path),
        added: entry.added,
        deleted: entry.deleted,
        totalLoc: entry.totalLoc,
        isBinary: entry.isBinary,
        riskCategories: risk.riskCategories,
        isHighRisk: risk.isHighRisk,
        inDegree: inDegree.get(entry.path) ?? 0,
        outDegree: outDegree.get(entry.path) ?? 0,
      });
    }),
  );

  const totalLoc = totalAdded + totalDeleted;
  const reasons: DiffSplitReason[] = [];
  if (totalLoc > maxLocThreshold) reasons.push("loc_exceeded");
  if (nodes.length > maxFilesThreshold) reasons.push("files_exceeded");
  const splitAdvisory = Object.freeze({
    recommended: reasons.length > 0,
    reasons: Object.freeze(reasons),
    totalLoc,
    fileCount: nodes.length,
    maxLocThreshold,
    maxFilesThreshold,
    suggestedClusters: buildSuggestedClusters(nodes, edges),
  });

  const summary = Object.freeze({
    fileCount: nodes.length,
    totalAdded,
    totalDeleted,
    totalLoc,
    binaryFileCount,
    highRiskFileCount: highRiskFiles.length,
    internalEdgeCount: edges.filter((e) => e.kind === "changed_internal").length,
    externalEdgeCount: edges.filter((e) => e.kind === "external").length,
  });
  const frozenRisk = Object.freeze(riskSummary);
  const frozenHighRisk = Object.freeze(highRiskFiles);
  const graphDigest = createHash("sha256")
    .update(
      JSON.stringify({
        schema: "afdesk-diff-walkthrough/1",
        summary,
        splitAdvisory,
        riskSummary: frozenRisk,
        highRiskFiles: frozenHighRisk,
        nodes,
        edges,
      }),
      "utf8",
    )
    .digest("hex");

  return Object.freeze({
    schema: "afdesk-diff-walkthrough/1",
    summary,
    splitAdvisory,
    riskSummary: frozenRisk,
    highRiskFiles: frozenHighRisk,
    nodes,
    edges,
    graphDigest,
  });
}
