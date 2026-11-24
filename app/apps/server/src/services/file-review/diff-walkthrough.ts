import { createHash } from "node:crypto";
import { badRequest } from "../errors";

export const DEFAULT_SPLIT_MAX_LOC = 1_500;
export const DEFAULT_SPLIT_MAX_FILES = 25;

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

const ALL_RISK_CATEGORIES: readonly DiffRiskCategory[] = [
  "af_ledger_or_control",
  "db_migration",
  "path_anomaly",
  "security_boundary",
  "supply_chain_or_ci",
  "test_or_gate_surface",
];

const AF_LEDGER_PATH_RE =
  /(?:^|\/)\.?agent-flow(?:\/|$)|(?:^|\/)(?:ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|tools\.lock\.json|run\.lock)$/i;

const SECURITY_BOUNDARY_PATH_RE =
  /(?:auth|secret|vault|crypt|key|token|session|permission|channel|security|cert|ssrf)|(?:^|\/)afdesk-flags\.ts$|(?:^|\/)\.env(?:\.|$)/i;

const SUPPLY_CHAIN_PATH_RE =
  /(?:^|\/)(?:\.git|\.github|\.husky)(?:\/|$)|(?:^|\/)(?:package\.json|pnpm-lock\.yaml|package-lock\.json|yarn\.lock|bun\.lockb|cargo\.toml|cargo\.lock|pyproject\.toml|uv\.lock|\.npmrc|\.yarnrc|dockerfile|makefile)$/i;

const DB_MIGRATION_PATH_RE =
  /(?:^|\/)(?:migrations?|drizzle|prisma\/migrations|alembic|schema)(?:\/|$)|(?:^|\/)schema\.(?:ts|sql)$|\.sql$/i;

const TEST_OR_GATE_PATH_RE =
  /(?:^|\/)(?:tests?|__tests__)(?:\/|$)|(?:\.test|\.spec|_test)\.[A-Za-z0-9]+$|(?:^|\/)test_[^/]+\.py$|(?:^|\/)(?:biome\.json|tsconfig[^/]*\.json|vitest\.config\.[^/]+|lint-af-boundaries\.mjs|lint-diff\.sh)$/i;

const PATH_TRAVERSAL_RE = /(?:^|\/)\.\.(?:\/|$)/;
const ABSOLUTE_OR_HOME_PATH_RE = /^(?:\/|~|[A-Za-z]:\/)/;
const NON_NEGATIVE_INT_RE = /^\d+$/;

const JS_TS_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);
const JS_TS_RESOLVE_CANDIDATES = [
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

const JS_FROM_IMPORT_RE =
  /\b(?:import|export)\s+(?:type\s+)?(?:[\s\S]{0,2048}?)\bfrom\s*["']([^"'\r\n]+)["']/g;
const JS_SIDE_EFFECT_IMPORT_RE = /\bimport\s*["']([^"'\r\n]+)["']/g;
const JS_REQUIRE_RE = /\brequire\s*\(\s*["']([^"'\r\n]+)["']\s*\)/g;
const JS_DYNAMIC_IMPORT_RE = /\bimport\s*\(\s*["']([^"'\r\n]+)["']\s*\)/g;

const RUST_USE_RE = /\buse\s+(crate|super|self)::([A-Za-z0-9_:{}*,\s]+)/g;
const RUST_MOD_RE = /\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/g;

const PY_FROM_IMPORT_RE =
  /^[ \t]*from[ \t]+(\.+[A-Za-z0-9_.]*|[A-Za-z_][A-Za-z0-9_.]*)[ \t]+import\b/gm;
const PY_IMPORT_RE = /^[ \t]*import[ \t]+([A-Za-z0-9_., \t]+)$/gm;

function compareCodeUnits(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

function unquoteGitPath(raw: string): string {
  if (raw.length < 2 || !raw.startsWith('"') || !raw.endsWith('"')) {
    return raw;
  }
  const inner = raw.slice(1, -1);
  const bytes: number[] = [];
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (ch !== "\\") {
      for (const b of Buffer.from(ch ?? "", "utf8")) {
        bytes.push(b);
      }
      continue;
    }
    const next = inner[i + 1];
    if (next === undefined) {
      bytes.push(92);
      break;
    }
    if (next >= "0" && next <= "7") {
      const oct = inner.slice(i + 1, i + 4);
      if (/^[0-7]{3}$/.test(oct)) {
        bytes.push(Number.parseInt(oct, 8));
        i += 3;
        continue;
      }
    }
    i += 1;
    switch (next) {
      case "n":
        bytes.push(10);
        break;
      case "r":
        bytes.push(13);
        break;
      case "t":
        bytes.push(9);
        break;
      case "b":
        bytes.push(8);
        break;
      case "f":
        bytes.push(12);
        break;
      case '"':
        bytes.push(34);
        break;
      case "\\":
        bytes.push(92);
        break;
      default:
        for (const b of Buffer.from(next, "utf8")) {
          bytes.push(b);
        }
        break;
    }
  }
  return Buffer.from(bytes).toString("utf8");
}

function normalizePosixPath(raw: string): string {
  let normalized = raw.replace(/\\/g, "/");
  while (normalized.startsWith("./")) {
    normalized = normalized.slice(2);
  }
  normalized = normalized.replace(/\/{2,}/g, "/");
  return normalized;
}

function parseRenamePath(rawSegment: string): {
  readonly path: string;
  readonly previousPath?: string;
} {
  const unquoted = unquoteGitPath(rawSegment.trim());
  const braceStart = unquoted.indexOf("{");
  const braceEnd = braceStart >= 0 ? unquoted.indexOf("}", braceStart + 1) : -1;
  if (braceStart >= 0 && braceEnd > braceStart) {
    const inside = unquoted.slice(braceStart + 1, braceEnd);
    const arrow = inside.indexOf(" => ");
    if (arrow >= 0) {
      const prefix = unquoted.slice(0, braceStart);
      const suffix = unquoted.slice(braceEnd + 1);
      const oldPart = inside.slice(0, arrow);
      const newPart = inside.slice(arrow + 4);
      const prev = normalizePosixPath(`${prefix}${oldPart}${suffix}`);
      const next = normalizePosixPath(`${prefix}${newPart}${suffix}`);
      return { path: next, previousPath: prev };
    }
  }
  const plainArrow = unquoted.indexOf(" => ");
  if (plainArrow >= 0) {
    const prev = normalizePosixPath(unquoteGitPath(unquoted.slice(0, plainArrow).trim()));
    const next = normalizePosixPath(unquoteGitPath(unquoted.slice(plainArrow + 4).trim()));
    return { path: next, previousPath: prev };
  }
  return { path: normalizePosixPath(unquoted) };
}

export function parseGitDiffNumstat(numstat: string): readonly NumstatFileEntry[] {
  if (typeof numstat !== "string") {
    throw badRequest("numstat must be a string", "invalid_numstat_input");
  }
  const byPath = new Map<
    string,
    { added: number; deleted: number; isBinary: boolean; previousPath?: string }
  >();
  const lines = numstat.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (line === undefined || line.trim().length === 0) continue;
    const firstTab = line.indexOf("\t");
    const secondTab = firstTab >= 0 ? line.indexOf("\t", firstTab + 1) : -1;
    if (firstTab < 0 || secondTab < 0) {
      throw badRequest(
        `Malformed git diff --numstat line at index ${i + 1}`,
        "invalid_numstat_line",
      );
    }
    const addedRaw = line.slice(0, firstTab).trim();
    const deletedRaw = line.slice(firstTab + 1, secondTab).trim();
    const pathRaw = line.slice(secondTab + 1);
    if (pathRaw.trim().length === 0) {
      throw badRequest(
        `Missing file path in git diff --numstat line ${i + 1}`,
        "invalid_numstat_line",
      );
    }
    let added = 0;
    let deleted = 0;
    let isBinary = false;
    if (addedRaw === "-" && deletedRaw === "-") {
      isBinary = true;
    } else if (NON_NEGATIVE_INT_RE.test(addedRaw) && NON_NEGATIVE_INT_RE.test(deletedRaw)) {
      added = Number(addedRaw);
      deleted = Number(deletedRaw);
      if (!Number.isSafeInteger(added) || !Number.isSafeInteger(deleted)) {
        throw badRequest(
          `Numeric overflow in git diff --numstat line ${i + 1}`,
          "invalid_numstat_line",
        );
      }
    } else {
      throw badRequest(
        `Invalid line counts in git diff --numstat line ${i + 1}`,
        "invalid_numstat_line",
      );
    }
    const parsedPath = parseRenamePath(pathRaw);
    if (parsedPath.path.length === 0) {
      throw badRequest(
        `Empty normalized path in git diff --numstat line ${i + 1}`,
        "invalid_numstat_line",
      );
    }
    const existing = byPath.get(parsedPath.path);
    if (existing) {
      existing.added += added;
      existing.deleted += deleted;
      existing.isBinary = existing.isBinary || isBinary;
      if (!existing.previousPath && parsedPath.previousPath) {
        existing.previousPath = parsedPath.previousPath;
      }
    } else {
      byPath.set(parsedPath.path, {
        added,
        deleted,
        isBinary,
        ...(parsedPath.previousPath ? { previousPath: parsedPath.previousPath } : {}),
      });
    }
  }

  const entries: NumstatFileEntry[] = [];
  for (const [path, info] of byPath.entries()) {
    entries.push(
      Object.freeze({
        path,
        ...(info.previousPath ? { previousPath: info.previousPath } : {}),
        added: info.added,
        deleted: info.deleted,
        totalLoc: info.added + info.deleted,
        isBinary: info.isBinary,
      }),
    );
  }
  entries.sort((a, b) => compareCodeUnits(a.path, b.path));
  return Object.freeze(entries);
}

function classifySinglePath(rawPath: string, out: Set<DiffRiskCategory>): void {
  const normalized = rawPath.replace(/\\/g, "/");
  if (
    hasControlChars(normalized) ||
    ABSOLUTE_OR_HOME_PATH_RE.test(normalized) ||
    PATH_TRAVERSAL_RE.test(normalized)
  ) {
    out.add("path_anomaly");
  }
  if (AF_LEDGER_PATH_RE.test(normalized)) {
    out.add("af_ledger_or_control");
  }
  if (SECURITY_BOUNDARY_PATH_RE.test(normalized)) {
    out.add("security_boundary");
  }
  if (SUPPLY_CHAIN_PATH_RE.test(normalized)) {
    out.add("supply_chain_or_ci");
  }
  if (DB_MIGRATION_PATH_RE.test(normalized)) {
    out.add("db_migration");
  }
  if (TEST_OR_GATE_PATH_RE.test(normalized)) {
    out.add("test_or_gate_surface");
  }
}

export function classifyDiffPathRisk(
  path: string,
  previousPath?: string,
): { readonly riskCategories: readonly DiffRiskCategory[]; readonly isHighRisk: boolean } {
  const categories = new Set<DiffRiskCategory>();
  classifySinglePath(path, categories);
  if (previousPath) {
    classifySinglePath(previousPath, categories);
  }
  const sorted = [...categories].sort(compareCodeUnits);
  return {
    riskCategories: Object.freeze(sorted),
    isHighRisk: sorted.length > 0,
  };
}

function stripCStyleComments(source: string): string {
  const slash = "/";
  const star = "*";
  const out: string[] = [];
  let inSingle = false;
  let inDouble = false;
  let inTemplate = false;
  let inLineComment = false;
  let inBlockComment = false;
  for (let i = 0; i < source.length; i += 1) {
    const ch = source[i] ?? "";
    const next = source[i + 1] ?? "";
    if (inLineComment) {
      if (ch === "\n") {
        inLineComment = false;
        out.push("\n");
      }
      continue;
    }
    if (inBlockComment) {
      if (ch === star && next === slash) {
        inBlockComment = false;
        i += 1;
        out.push(" ");
      } else if (ch === "\n") {
        out.push("\n");
      }
      continue;
    }
    if (inSingle) {
      out.push(ch);
      if (ch === "\\" && next.length > 0) {
        out.push(next);
        i += 1;
      } else if (ch === "'") {
        inSingle = false;
      }
      continue;
    }
    if (inDouble) {
      out.push(ch);
      if (ch === "\\" && next.length > 0) {
        out.push(next);
        i += 1;
      } else if (ch === '"') {
        inDouble = false;
      }
      continue;
    }
    if (inTemplate) {
      out.push(ch);
      if (ch === "\\" && next.length > 0) {
        out.push(next);
        i += 1;
      } else if (ch === "`") {
        inTemplate = false;
      }
      continue;
    }
    if (ch === slash && next === slash) {
      inLineComment = true;
      i += 1;
      continue;
    }
    if (ch === slash && next === star) {
      inBlockComment = true;
      i += 1;
      continue;
    }
    if (ch === "'") {
      inSingle = true;
    } else if (ch === '"') {
      inDouble = true;
    } else if (ch === "`") {
      inTemplate = true;
    }
    out.push(ch);
  }
  return out.join("");
}

function fileExtensionOf(filePath: string): string {
  const slash = filePath.lastIndexOf("/");
  const base = slash >= 0 ? filePath.slice(slash + 1) : filePath;
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot).toLowerCase() : "";
}

function dirnamePosix(filePath: string): string {
  const slash = filePath.lastIndexOf("/");
  return slash >= 0 ? filePath.slice(0, slash) : "";
}

function joinNormalizedRelative(fromDir: string, relSpec: string): string | null {
  const baseParts = fromDir.length > 0 ? fromDir.split("/").filter(Boolean) : [];
  const relParts = relSpec.replace(/\\/g, "/").split("/");
  const stack = [...baseParts];
  for (const part of relParts) {
    if (part.length === 0 || part === ".") continue;
    if (part === "..") {
      if (stack.length === 0) return null;
      stack.pop();
    } else {
      stack.push(part);
    }
  }
  return stack.join("/");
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

function extractJsTsSpecifiers(content: string): readonly string[] {
  const stripped = stripCStyleComments(content);
  const found = new Set<string>();
  for (const re of [
    JS_FROM_IMPORT_RE,
    JS_SIDE_EFFECT_IMPORT_RE,
    JS_REQUIRE_RE,
    JS_DYNAMIC_IMPORT_RE,
  ]) {
    re.lastIndex = 0;
    let match = re.exec(stripped);
    while (match !== null) {
      const spec = match[1]?.trim();
      if (spec && spec.length > 0) {
        found.add(spec);
      }
      match = re.exec(stripped);
    }
  }
  return [...found].sort(compareCodeUnits);
}

function resolveJsTsEdge(
  fromPath: string,
  specifier: string,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): { readonly to: string; readonly kind: DiffDependencyEdgeKind } {
  if (
    !specifier.startsWith("./") &&
    !specifier.startsWith("../") &&
    specifier !== "." &&
    specifier !== ".."
  ) {
    return { to: specifier, kind: "external" };
  }
  const fromDir = dirnamePosix(fromPath);
  const baseTarget = joinNormalizedRelative(fromDir, specifier);
  if (!baseTarget) {
    return { to: specifier, kind: "external" };
  }
  const candidates: string[] = [baseTarget];
  const ext = fileExtensionOf(baseTarget);
  if (ext === ".js" || ext === ".jsx" || ext === ".mjs" || ext === ".cjs") {
    const stem = baseTarget.slice(0, baseTarget.length - ext.length);
    for (const alt of [".ts", ".tsx", ".mts", ".cts"]) {
      candidates.push(`${stem}${alt}`);
    }
  } else if (ext.length === 0) {
    for (const suffix of JS_TS_RESOLVE_CANDIDATES) {
      candidates.push(`${baseTarget}${suffix}`);
    }
  }
  for (const candidate of candidates) {
    if (changedSet.has(candidate)) {
      return { to: candidate, kind: "changed_internal" };
    }
  }
  for (const candidate of candidates) {
    if (knownSet.has(candidate)) {
      return { to: candidate, kind: "repo_internal" };
    }
  }
  return { to: baseTarget, kind: "repo_internal" };
}

function rustCrateSrcDir(fromPath: string): string {
  const marker = "/src/";
  const idx = fromPath.indexOf(marker);
  if (idx >= 0) {
    return fromPath.slice(0, idx + marker.length - 1);
  }
  return dirnamePosix(fromPath);
}

function resolveRustModulePath(
  baseDir: string,
  segments: readonly string[],
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): { readonly to: string; readonly kind: DiffDependencyEdgeKind } {
  const joined = segments.join("/");
  const base = baseDir.length > 0 ? `${baseDir}/${joined}` : joined;
  const candidates = [`${base}.rs`, `${base}/mod.rs`];
  for (const candidate of candidates) {
    if (changedSet.has(candidate)) return { to: candidate, kind: "changed_internal" };
  }
  for (const candidate of candidates) {
    if (knownSet.has(candidate)) return { to: candidate, kind: "repo_internal" };
  }
  return { to: `${base}.rs`, kind: "repo_internal" };
}

function extractRustEdges(
  fromPath: string,
  content: string,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): readonly DiffDependencyEdge[] {
  const stripped = stripCStyleComments(content);
  const edges: DiffDependencyEdge[] = [];
  const fromDir = dirnamePosix(fromPath);
  const crateSrc = rustCrateSrcDir(fromPath);

  RUST_MOD_RE.lastIndex = 0;
  let modMatch = RUST_MOD_RE.exec(stripped);
  while (modMatch !== null) {
    const modName = modMatch[1];
    if (modName) {
      const resolved = resolveRustModulePath(fromDir, [modName], changedSet, knownSet);
      edges.push({
        from: fromPath,
        to: resolved.to,
        specifier: `mod ${modName}`,
        kind: resolved.kind,
      });
    }
    modMatch = RUST_MOD_RE.exec(stripped);
  }

  RUST_USE_RE.lastIndex = 0;
  let useMatch = RUST_USE_RE.exec(stripped);
  while (useMatch !== null) {
    const anchor = useMatch[1];
    const rest = useMatch[2]?.split(";")[0]?.trim() ?? "";
    const firstSeg = rest.split("::")[0]?.replace(/[^A-Za-z0-9_]/g, "") ?? "";
    if (anchor && firstSeg.length > 0) {
      let targetDir = crateSrc;
      if (anchor === "self") {
        targetDir = fromDir;
      } else if (anchor === "super") {
        targetDir = dirnamePosix(fromDir);
      }
      const resolved = resolveRustModulePath(targetDir, [firstSeg], changedSet, knownSet);
      edges.push({
        from: fromPath,
        to: resolved.to,
        specifier: `${anchor}::${firstSeg}`,
        kind: resolved.kind,
      });
    }
    useMatch = RUST_USE_RE.exec(stripped);
  }
  return edges;
}

function extractPythonEdges(
  fromPath: string,
  content: string,
  changedSet: ReadonlySet<string>,
  knownSet: ReadonlySet<string>,
): readonly DiffDependencyEdge[] {
  const edges: DiffDependencyEdge[] = [];
  const fromDir = dirnamePosix(fromPath);

  PY_FROM_IMPORT_RE.lastIndex = 0;
  let fromMatch = PY_FROM_IMPORT_RE.exec(content);
  while (fromMatch !== null) {
    const spec = fromMatch[1]?.trim() ?? "";
    if (spec.startsWith(".")) {
      let dots = 0;
      while (dots < spec.length && spec[dots] === ".") dots += 1;
      const tail = spec.slice(dots).replace(/\./g, "/");
      const ups = "../".repeat(Math.max(0, dots - 1));
      const rel = tail.length > 0 ? `${ups}${tail}` : ups || ".";
      const base = joinNormalizedRelative(fromDir, rel);
      if (base) {
        const candidates = [`${base}.py`, `${base}/__init__.py`];
        let matched: { to: string; kind: DiffDependencyEdgeKind } = {
          to: `${base}.py`,
          kind: "repo_internal",
        };
        for (const c of candidates) {
          if (changedSet.has(c)) {
            matched = { to: c, kind: "changed_internal" };
            break;
          }
          if (knownSet.has(c)) {
            matched = { to: c, kind: "repo_internal" };
            break;
          }
        }
        edges.push({ from: fromPath, to: matched.to, specifier: spec, kind: matched.kind });
      }
    } else if (spec.length > 0) {
      const asPath = spec.replace(/\./g, "/");
      const candidates = [`${asPath}.py`, `${asPath}/__init__.py`];
      let matched: { to: string; kind: DiffDependencyEdgeKind } = { to: spec, kind: "external" };
      for (const c of candidates) {
        if (changedSet.has(c)) {
          matched = { to: c, kind: "changed_internal" };
          break;
        }
        if (knownSet.has(c)) {
          matched = { to: c, kind: "repo_internal" };
          break;
        }
      }
      edges.push({ from: fromPath, to: matched.to, specifier: spec, kind: matched.kind });
    }
    fromMatch = PY_FROM_IMPORT_RE.exec(content);
  }

  PY_IMPORT_RE.lastIndex = 0;
  let impMatch = PY_IMPORT_RE.exec(content);
  while (impMatch !== null) {
    const rawList = impMatch[1]?.split("#")[0] ?? "";
    for (const part of rawList.split(",")) {
      const token = part.trim().split(/\s+/)[0]?.trim() ?? "";
      if (token.length === 0) continue;
      const asPath = token.replace(/\./g, "/");
      const candidates = [`${asPath}.py`, `${asPath}/__init__.py`];
      let matched: { to: string; kind: DiffDependencyEdgeKind } = { to: token, kind: "external" };
      for (const c of candidates) {
        if (changedSet.has(c)) {
          matched = { to: c, kind: "changed_internal" };
          break;
        }
        if (knownSet.has(c)) {
          matched = { to: c, kind: "repo_internal" };
          break;
        }
      }
      edges.push({ from: fromPath, to: matched.to, specifier: token, kind: matched.kind });
    }
    impMatch = PY_IMPORT_RE.exec(content);
  }
  return edges;
}

function getFileContent(
  fileContents: ReadonlyMap<string, string> | Readonly<Record<string, string>> | undefined,
  path: string,
): string | undefined {
  if (!fileContents) return undefined;
  if (fileContents instanceof Map) {
    return fileContents.get(path);
  }
  const record = fileContents as Readonly<Record<string, string>>;
  return Object.hasOwn(record, path) ? record[path] : undefined;
}

function validateThreshold(value: number | undefined, fallback: number, name: string): number {
  if (value === undefined) return fallback;
  if (!Number.isInteger(value) || value < 1) {
    throw badRequest(`${name} must be a positive integer`, "invalid_walkthrough_option");
  }
  return value;
}

function buildSuggestedClusters(
  nodes: readonly DiffWalkthroughNode[],
  edges: readonly DiffDependencyEdge[],
): readonly DiffWalkthroughCluster[] {
  const adjacency = new Map<string, Set<string>>();
  for (const node of nodes) {
    adjacency.set(node.path, new Set<string>());
  }
  for (const edge of edges) {
    if (edge.kind !== "changed_internal") continue;
    adjacency.get(edge.from)?.add(edge.to);
    adjacency.get(edge.to)?.add(edge.from);
  }

  const visited = new Set<string>();
  const rawClusters: {
    readonly scope: string;
    readonly files: readonly string[];
    readonly totalLoc: number;
    readonly isHighRisk: boolean;
  }[] = [];
  const nodeByPath = new Map(nodes.map((n) => [n.path, n]));

  const isolatedByScope = new Map<string, DiffWalkthroughNode[]>();
  for (const node of nodes) {
    if (visited.has(node.path)) continue;
    const neighbors = adjacency.get(node.path);
    if (!neighbors || neighbors.size === 0) {
      visited.add(node.path);
      const bucket = isolatedByScope.get(node.scope) ?? [];
      bucket.push(node);
      isolatedByScope.set(node.scope, bucket);
      continue;
    }
    const component: string[] = [];
    const queue: string[] = [node.path];
    visited.add(node.path);
    while (queue.length > 0) {
      const current = queue.shift();
      if (!current) continue;
      component.push(current);
      const nextNeighbors = [...(adjacency.get(current) ?? [])].sort(compareCodeUnits);
      for (const neighbor of nextNeighbors) {
        if (!visited.has(neighbor)) {
          visited.add(neighbor);
          queue.push(neighbor);
        }
      }
    }
    component.sort(compareCodeUnits);
    let totalLoc = 0;
    let isHighRisk = false;
    const scopeCounts = new Map<string, number>();
    for (const filePath of component) {
      const item = nodeByPath.get(filePath);
      if (!item) continue;
      totalLoc += item.totalLoc;
      if (item.isHighRisk) isHighRisk = true;
      scopeCounts.set(item.scope, (scopeCounts.get(item.scope) ?? 0) + 1);
    }
    const dominantScope =
      [...scopeCounts.entries()].sort((a, b) =>
        b[1] !== a[1] ? b[1] - a[1] : compareCodeUnits(a[0], b[0]),
      )[0]?.[0] ?? ".";
    rawClusters.push({
      scope: dominantScope,
      files: Object.freeze(component),
      totalLoc,
      isHighRisk,
    });
  }

  for (const [scope, bucket] of isolatedByScope.entries()) {
    const files = bucket.map((n) => n.path).sort(compareCodeUnits);
    const totalLoc = bucket.reduce((sum, n) => sum + n.totalLoc, 0);
    const isHighRisk = bucket.some((n) => n.isHighRisk);
    rawClusters.push({
      scope,
      files: Object.freeze(files),
      totalLoc,
      isHighRisk,
    });
  }

  rawClusters.sort((a, b) => {
    const scopeCmp = compareCodeUnits(a.scope, b.scope);
    if (scopeCmp !== 0) return scopeCmp;
    return compareCodeUnits(a.files[0] ?? "", b.files[0] ?? "");
  });

  return Object.freeze(
    rawClusters.map((cluster, idx) =>
      Object.freeze({
        id: `cluster-${String(idx + 1).padStart(2, "0")}`,
        scope: cluster.scope,
        files: cluster.files,
        totalLoc: cluster.totalLoc,
        isHighRisk: cluster.isHighRisk,
      }),
    ),
  );
}

export function buildDiffWalkthrough(input: BuildDiffWalkthroughInput): DiffWalkthroughResult {
  if (!input || typeof input !== "object") {
    throw badRequest("Diff walkthrough input must be an object", "invalid_walkthrough_input");
  }
  const maxLocThreshold = validateThreshold(
    input.maxLocThreshold,
    DEFAULT_SPLIT_MAX_LOC,
    "maxLocThreshold",
  );
  const maxFilesThreshold = validateThreshold(
    input.maxFilesThreshold,
    DEFAULT_SPLIT_MAX_FILES,
    "maxFilesThreshold",
  );

  const entries = parseGitDiffNumstat(input.numstat);
  const changedSet = new Set(entries.map((e) => e.path));
  const knownSet = new Set<string>(changedSet);
  if (input.knownRepoFiles) {
    for (const knownPath of input.knownRepoFiles) {
      if (typeof knownPath === "string" && knownPath.trim().length > 0) {
        knownSet.add(normalizePosixPath(knownPath));
      }
    }
  }

  const rawEdges: DiffDependencyEdge[] = [];
  for (const entry of entries) {
    const content = getFileContent(input.fileContents, entry.path);
    if (typeof content !== "string" || content.length === 0) continue;
    const ext = fileExtensionOf(entry.path);
    if (JS_TS_EXTENSIONS.has(ext)) {
      for (const specifier of extractJsTsSpecifiers(content)) {
        const resolved = resolveJsTsEdge(entry.path, specifier, changedSet, knownSet);
        rawEdges.push({
          from: entry.path,
          to: resolved.to,
          specifier,
          kind: resolved.kind,
        });
      }
    } else if (ext === ".rs") {
      rawEdges.push(...extractRustEdges(entry.path, content, changedSet, knownSet));
    } else if (ext === ".py") {
      rawEdges.push(...extractPythonEdges(entry.path, content, changedSet, knownSet));
    }
  }

  const edgeDedup = new Map<string, DiffDependencyEdge>();
  for (const edge of rawEdges) {
    if (edge.from === edge.to && edge.kind === "changed_internal") continue;
    const key = `${edge.from}\0${edge.to}\0${edge.specifier}\0${edge.kind}`;
    if (!edgeDedup.has(key)) {
      edgeDedup.set(key, Object.freeze(edge));
    }
  }
  const edges = [...edgeDedup.values()].sort((a, b) => {
    const c1 = compareCodeUnits(a.from, b.from);
    if (c1 !== 0) return c1;
    const c2 = compareCodeUnits(a.to, b.to);
    if (c2 !== 0) return c2;
    const c3 = compareCodeUnits(a.specifier, b.specifier);
    if (c3 !== 0) return c3;
    return compareCodeUnits(a.kind, b.kind);
  });

  const inDegree = new Map<string, number>();
  const outDegree = new Map<string, number>();
  for (const edge of edges) {
    if (edge.kind !== "changed_internal") continue;
    outDegree.set(edge.from, (outDegree.get(edge.from) ?? 0) + 1);
    inDegree.set(edge.to, (inDegree.get(edge.to) ?? 0) + 1);
  }

  const riskCounts: Record<DiffRiskCategory, number> = {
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

  const nodes: DiffWalkthroughNode[] = entries.map((entry) => {
    totalAdded += entry.added;
    totalDeleted += entry.deleted;
    if (entry.isBinary) binaryFileCount += 1;
    const risk = classifyDiffPathRisk(entry.path, entry.previousPath);
    for (const category of risk.riskCategories) {
      riskCounts[category] += 1;
    }
    if (risk.isHighRisk) {
      highRiskFiles.push(entry.path);
    }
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
  });

  const totalLoc = totalAdded + totalDeleted;
  const splitReasons: DiffSplitReason[] = [];
  if (totalLoc > maxLocThreshold) {
    splitReasons.push("loc_exceeded");
  }
  if (nodes.length > maxFilesThreshold) {
    splitReasons.push("files_exceeded");
  }

  const suggestedClusters = buildSuggestedClusters(nodes, edges);
  const splitAdvisory: DiffSplitAdvisory = Object.freeze({
    recommended: splitReasons.length > 0,
    reasons: Object.freeze(splitReasons),
    totalLoc,
    fileCount: nodes.length,
    maxLocThreshold,
    maxFilesThreshold,
    suggestedClusters,
  });

  const internalEdgeCount = edges.filter((e) => e.kind === "changed_internal").length;
  const externalEdgeCount = edges.filter((e) => e.kind === "external").length;

  const riskSummary: Record<DiffRiskCategory, number> = {
    af_ledger_or_control: riskCounts.af_ledger_or_control,
    db_migration: riskCounts.db_migration,
    path_anomaly: riskCounts.path_anomaly,
    security_boundary: riskCounts.security_boundary,
    supply_chain_or_ci: riskCounts.supply_chain_or_ci,
    test_or_gate_surface: riskCounts.test_or_gate_surface,
  };
  for (const key of ALL_RISK_CATEGORIES) {
    riskSummary[key] = riskCounts[key];
  }

  const summary = Object.freeze({
    fileCount: nodes.length,
    totalAdded,
    totalDeleted,
    totalLoc,
    binaryFileCount,
    highRiskFileCount: highRiskFiles.length,
    internalEdgeCount,
    externalEdgeCount,
  });

  const frozenNodes = Object.freeze(nodes);
  const frozenEdges = Object.freeze(edges);
  const frozenHighRiskFiles = Object.freeze(highRiskFiles);
  const frozenRiskSummary = Object.freeze(riskSummary);

  const canonicalPayload = JSON.stringify({
    schema: "afdesk-diff-walkthrough/1",
    summary,
    splitAdvisory,
    riskSummary: frozenRiskSummary,
    highRiskFiles: frozenHighRiskFiles,
    nodes: frozenNodes,
    edges: frozenEdges,
  });
  const graphDigest = createHash("sha256").update(canonicalPayload, "utf8").digest("hex");

  return Object.freeze({
    schema: "afdesk-diff-walkthrough/1",
    summary,
    splitAdvisory,
    riskSummary: frozenRiskSummary,
    highRiskFiles: frozenHighRiskFiles,
    nodes: frozenNodes,
    edges: frozenEdges,
    graphDigest,
  });
}
