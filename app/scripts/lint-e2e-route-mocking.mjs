import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, realpathSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { extname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

let cachedParseSync = null;

function getAstParseSync() {
  if (cachedParseSync) return cachedParseSync;
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("lint-e2e-route-mocking: rolldown/experimental parseSync unavailable");
  }
  cachedParseSync = rolldownExp.parseSync;
  return cachedParseSync;
}

export const ROUTE_MOCKING_RULES = Object.freeze({
  API_ROUTE_INTERCEPT: "e2e-api-route-intercept",
  API_ROUTE_FULFILL: "e2e-api-route-fulfill",
  STALE_ENTRY: "e2e-route-mocking-stale-entry",
  BASELINE_GREW: "e2e-route-mocking-baseline-grew",
  BASELINE_MALFORMED: "e2e-route-mocking-baseline-malformed",
  PARSE_ERROR: "e2e-route-mocking-parse-error",
});

const REMEDIATION = Object.freeze({
  [ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT]:
    "Drive the real af-desk-server instead of intercepting /api/ routes; seed state through the server API or its data dir. The shrink-only baseline never admits new entries.",
  [ROUTE_MOCKING_RULES.API_ROUTE_FULFILL]:
    "Do not answer /api/ requests with route.fulfill; let the real server respond. The shrink-only baseline never admits new entries.",
  [ROUTE_MOCKING_RULES.STALE_ENTRY]:
    "The listed interception is gone; delete its line from the shrink-only baseline.",
  [ROUTE_MOCKING_RULES.BASELINE_GREW]:
    "The shrink-only baseline may only lose lines; remove the new /api/ interception instead of listing it.",
  [ROUTE_MOCKING_RULES.BASELINE_MALFORMED]:
    "Each baseline line is `<file>\\t<ruleId>\\t<key>` exactly as printed by --print-baseline.",
  [ROUTE_MOCKING_RULES.PARSE_ERROR]:
    "Fix the syntax error so static analysis can inspect every route interception.",
});

const SCAN_ROOTS = Object.freeze(["apps/web/e2e"]);
export const DEFAULT_BASELINE_REL = "scripts/e2e-route-mocking-pending.txt";
const DEFAULT_GROWTH_BASE = "origin/main";
const SCRIPT_REL = "scripts/lint-e2e-route-mocking.mjs";

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);
const SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".git",
  ".turbo",
  "test-results",
  "playwright-report",
]);
const ROUTE_METHODS = new Set(["route", "routeWebSocket"]);
const HAR_METHODS = new Set(["routeFromHAR"]);
const PROBE_URLS = Object.freeze([
  "http://127.0.0.1:4318/api/af-route-probe",
  "http://127.0.0.1:4318/api/af/incidents?probe=1",
  "ws://127.0.0.1:4318/api/ws",
]);
const KEY_MAX_CHARS = 160;

function parserFilenameFor(relPosix) {
  const ext = extname(relPosix).toLowerCase();
  if (ext === ".tsx" || ext === ".jsx" || ext === ".ts" || ext === ".js") return relPosix;
  if (ext === ".mts" || ext === ".cts") return `${relPosix}.ts`;
  return `${relPosix}.js`;
}

function isScannedFile(relPosix) {
  if (!SCAN_ROOTS.some((root) => relPosix.startsWith(`${root}/`))) return false;
  if (relPosix.split("/").some((segment) => SKIP_DIRS.has(segment))) return false;
  if (relPosix.endsWith(".d.ts") || relPosix.endsWith(".d.mts") || relPosix.endsWith(".d.cts")) {
    return false;
  }
  return CHECKED_EXTENSIONS.has(extname(relPosix).toLowerCase());
}

function positionAt(source, offset) {
  let line = 1;
  let lastNl = -1;
  const bound = Math.min(Math.max(0, offset ?? 0), source.length);
  for (let i = 0; i < bound; i += 1) {
    if (source[i] === "\n") {
      line += 1;
      lastNl = i;
    }
  }
  return { line, column: bound - lastNl };
}

function walkWithAncestors(node, visitor, ancestors = []) {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) walkWithAncestors(item, visitor, ancestors);
    return;
  }
  if (typeof node.type !== "string") return;
  visitor(node, ancestors);
  ancestors.push(node);
  for (const [key, value] of Object.entries(node)) {
    if (key === "start" || key === "end" || key === "loc" || key === "range") continue;
    if (value && typeof value === "object") walkWithAncestors(value, visitor, ancestors);
  }
  ancestors.pop();
}

function unwrapExpr(node) {
  let cur = node;
  while (cur) {
    if (
      cur.type === "TSNonNullExpression" ||
      cur.type === "TSAsExpression" ||
      cur.type === "TSSatisfiesExpression" ||
      cur.type === "TSTypeAssertion" ||
      cur.type === "ParenthesizedExpression" ||
      cur.type === "ChainExpression"
    ) {
      cur = cur.expression;
      continue;
    }
    return cur;
  }
  return cur;
}

function memberMethodName(callee) {
  const member = unwrapExpr(callee);
  if (member?.type !== "MemberExpression") return null;
  const prop = member.property;
  if (!member.computed && prop?.type === "Identifier") return prop.name;
  if (member.computed && prop?.type === "Literal" && typeof prop.value === "string") {
    return prop.value;
  }
  if (
    member.computed &&
    prop?.type === "TemplateLiteral" &&
    prop.expressions.length === 0 &&
    prop.quasis.length === 1
  ) {
    return prop.quasis[0].value.cooked;
  }
  return null;
}

function normalizeText(text) {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > KEY_MAX_CHARS ? `${flat.slice(0, KEY_MAX_CHARS)}…` : flat;
}

function sliceOf(source, node) {
  return source.slice(node.start, node.end);
}

function collectConstStrings(ast) {
  const seen = new Map();
  walkWithAncestors(ast, (node, ancestors) => {
    if (node.type !== "VariableDeclarator" || node.id?.type !== "Identifier") return;
    const decl = ancestors[ancestors.length - 1];
    const name = node.id.name;
    const value =
      decl?.type === "VariableDeclaration" && decl.kind === "const"
        ? staticStringOf(node.init, null)
        : null;
    if (seen.has(name)) {
      seen.set(name, null);
      return;
    }
    seen.set(name, value);
  });
  return seen;
}

function staticStringOf(rawNode, constStrings) {
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "TemplateLiteral") {
    const parts = [];
    for (let i = 0; i < node.quasis.length; i += 1) {
      parts.push(node.quasis[i].value.cooked ?? "");
      if (i < node.expressions.length) {
        const inner = staticStringOf(node.expressions[i], constStrings);
        parts.push(inner ?? "**");
      }
    }
    return parts.join("");
  }
  if (node.type === "Identifier" && constStrings) {
    return constStrings.get(node.name) ?? null;
  }
  if (node.type === "BinaryExpression" && node.operator === "+") {
    const left = staticStringOf(node.left, constStrings);
    const right = staticStringOf(node.right, constStrings);
    if (left === null && right === null) return null;
    return `${left ?? "**"}${right ?? "**"}`;
  }
  return null;
}

export function globToRegExp(glob) {
  let out = "^";
  let inGroup = false;
  for (let i = 0; i < glob.length; i += 1) {
    const ch = glob[i];
    if (ch === "*") {
      if (glob[i + 1] === "*") {
        out += ".*";
        i += 1;
      } else {
        out += "[^/]*";
      }
    } else if (ch === "?") {
      out += ".";
    } else if (ch === "{") {
      inGroup = true;
      out += "(";
    } else if (ch === "}" && inGroup) {
      inGroup = false;
      out += ")";
    } else if (ch === "," && inGroup) {
      out += "|";
    } else {
      out += ch.replace(/[\\^$.+()|[\]{}]/g, "\\$&");
    }
  }
  return new RegExp(`${out}$`);
}

function globTargetsApi(glob) {
  if (glob.includes("/api")) return true;
  let re;
  try {
    re = globToRegExp(glob);
  } catch {
    return true;
  }
  return PROBE_URLS.some((url) => re.test(url));
}

function regexTargetsApi(pattern, flags) {
  if (pattern.includes("api")) return true;
  let re;
  try {
    re = new RegExp(pattern, (flags ?? "").replace(/[gy]/g, ""));
  } catch {
    return true;
  }
  return PROBE_URLS.some((url) => re.test(url));
}

function classifyRouteCall(node, constStrings) {
  const method = memberMethodName(node.callee);
  if (!method) return null;
  if (HAR_METHODS.has(method)) return { method, targetsApi: true };
  if (!ROUTE_METHODS.has(method)) return null;
  const arg = unwrapExpr(node.arguments?.[0]);
  if (!arg) return { method, targetsApi: true };
  if (arg.type === "Literal" && arg.regex) {
    return { method, targetsApi: regexTargetsApi(arg.regex.pattern, arg.regex.flags) };
  }
  const glob = staticStringOf(arg, constStrings);
  if (glob === null) return { method, targetsApi: true };
  return { method, targetsApi: globTargetsApi(glob) };
}

function routeCallKey(source, node) {
  const calleeText = normalizeText(sliceOf(source, node.callee));
  const arg = node.arguments?.[0];
  const argText = arg ? normalizeText(sliceOf(source, arg)) : "";
  return `${calleeText}(${argText})`;
}

function functionLabel(node, parent) {
  if (node.type === "FunctionDeclaration" && node.id?.name) return node.id.name;
  if (node.type !== "FunctionExpression" && node.type !== "ArrowFunctionExpression") return null;
  if (node.id?.name) return node.id.name;
  if (parent?.type === "VariableDeclarator" && parent.id?.type === "Identifier") {
    return parent.id.name;
  }
  if ((parent?.type === "Property" || parent?.type === "MethodDefinition") && !parent.computed) {
    if (parent.key?.type === "Identifier") return parent.key.name;
  }
  return null;
}

function fulfillScope(ancestors, routeInfo) {
  for (let i = ancestors.length - 1; i >= 0; i -= 1) {
    const info = routeInfo.get(ancestors[i]);
    if (info) return info.targetsApi ? { scope: info.key } : null;
  }
  for (let i = ancestors.length - 1; i >= 0; i -= 1) {
    const label = functionLabel(ancestors[i], ancestors[i - 1]);
    if (label) return { scope: `${label}()` };
  }
  return { scope: "<module>" };
}

export function scanSourceForRouteMocking(source, relPosix) {
  const file = relPosix.replaceAll("\\", "/");
  const parseSync = getAstParseSync();
  const ast = parseSync(parserFilenameFor(file), source);
  if (Array.isArray(ast.errors) && ast.errors.length > 0) {
    const firstErr = ast.errors[0];
    const pos = positionAt(source, firstErr?.labels?.[0]?.start ?? 0);
    return {
      occurrences: [],
      parseErrors: [
        {
          ruleId: ROUTE_MOCKING_RULES.PARSE_ERROR,
          file,
          line: pos.line,
          column: pos.column,
          key: file,
          message: `Syntax error prevented route-mocking analysis: ${firstErr?.message ?? "parse failed"}`,
          remediation: REMEDIATION[ROUTE_MOCKING_RULES.PARSE_ERROR],
        },
      ],
    };
  }

  const program = ast.program ?? ast;
  const constStrings = collectConstStrings(program);
  const routeInfo = new Map();
  walkWithAncestors(program, (node) => {
    if (node.type !== "CallExpression") return;
    const info = classifyRouteCall(node, constStrings);
    if (info) routeInfo.set(node, { ...info, key: routeCallKey(source, node) });
  });

  const occurrences = [];
  walkWithAncestors(program, (node, ancestors) => {
    if (node.type !== "CallExpression") return;
    const info = routeInfo.get(node);
    if (info?.targetsApi) {
      const pos = positionAt(source, node.start);
      occurrences.push({
        ruleId: ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT,
        file,
        line: pos.line,
        column: pos.column,
        key: info.key,
      });
      return;
    }
    if (memberMethodName(node.callee) !== "fulfill") return;
    const scoped = fulfillScope(ancestors, routeInfo);
    if (!scoped) return;
    const pos = positionAt(source, node.start);
    occurrences.push({
      ruleId: ROUTE_MOCKING_RULES.API_ROUTE_FULFILL,
      file,
      line: pos.line,
      column: pos.column,
      key: `${normalizeText(sliceOf(source, node.callee))} @ ${scoped.scope}`,
    });
  });

  return { occurrences: sortByPosition(occurrences), parseErrors: [] };
}

function sortByPosition(items) {
  return [...items].sort((a, b) => {
    if (a.file !== b.file) return a.file < b.file ? -1 : 1;
    if (a.line !== b.line) return a.line - b.line;
    if (a.column !== b.column) return a.column - b.column;
    return a.ruleId < b.ruleId ? -1 : a.ruleId > b.ruleId ? 1 : 0;
  });
}

function entryId(entry) {
  return `${entry.file}\t${entry.ruleId}\t${entry.key}`;
}

export function formatBaseline(occurrences) {
  const lines = occurrences.map(entryId).sort();
  return lines.length === 0 ? "" : `${lines.join("\n")}\n`;
}

export function parseBaseline(text) {
  const entries = [];
  const errors = [];
  const rawLines = text.split("\n");
  if (rawLines[rawLines.length - 1] === "") rawLines.pop();
  rawLines.forEach((raw, idx) => {
    const lineNo = idx + 1;
    const parts = raw.split("\t");
    const [file, ruleId, key] = parts;
    const valid =
      parts.length === 3 &&
      isScannedFile(file ?? "") &&
      (ruleId === ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT ||
        ruleId === ROUTE_MOCKING_RULES.API_ROUTE_FULFILL) &&
      typeof key === "string" &&
      key.trim().length > 0 &&
      key === key.trim();
    if (!valid) {
      errors.push({ line: lineNo, text: raw });
      return;
    }
    entries.push({ line: lineNo, file, ruleId, key });
  });
  return { entries, errors };
}

function countBy(items) {
  const counts = new Map();
  for (const item of items) {
    const id = entryId(item);
    counts.set(id, (counts.get(id) ?? 0) + 1);
  }
  return counts;
}

function walkDirectory(rootDir, currentDir, out) {
  let entries;
  try {
    entries = readdirSync(currentDir, { withFileTypes: true });
  } catch (error) {
    if (error?.code === "ENOENT") return;
    throw error;
  }
  entries.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  for (const entry of entries) {
    const fullPath = join(currentDir, entry.name);
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(entry.name)) walkDirectory(rootDir, fullPath, out);
      continue;
    }
    if (!entry.isFile()) continue;
    const relPosix = relative(rootDir, fullPath).replaceAll("\\", "/");
    if (isScannedFile(relPosix)) out.push({ fullPath, relPosix });
  }
}

function git(cwd, args) {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
}

function tryGit(cwd, args) {
  try {
    return git(cwd, args);
  } catch {
    return null;
  }
}

function validateRef(ref) {
  if (typeof ref !== "string" || ref.trim().length === 0 || ref.startsWith("-")) {
    throw new Error(`Invalid --base ref: ${String(ref)}`);
  }
  if (/[\0\r\n]/.test(ref)) {
    throw new Error("Invalid control character in --base ref");
  }
}

function resolveGrowthBases(rootDir, explicitBase) {
  const topRaw = tryGit(rootDir, ["rev-parse", "--show-toplevel"]);
  if (topRaw === null) {
    if (explicitBase) throw new Error(`--base ${explicitBase} requires a git repository`);
    return { topLevel: null, bases: [] };
  }
  const topLevel = realpathSync(topRaw.replace(/[\r\n]+$/, ""));
  const candidates = [explicitBase ?? DEFAULT_GROWTH_BASE, "HEAD"];
  const bases = [];
  for (const ref of candidates) {
    validateRef(ref);
    const commit = tryGit(rootDir, ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`]);
    const mergeBase =
      commit === null
        ? ""
        : ref === "HEAD"
          ? commit.trim()
          : (tryGit(rootDir, ["merge-base", "HEAD", commit.trim()]) ?? "").trim();
    if (mergeBase.length === 0) {
      if (ref === explicitBase) throw new Error(`Unknown --base ref: ${explicitBase}`);
      continue;
    }
    if (!bases.some((b) => b.baseCommit === mergeBase)) {
      bases.push({ baseRef: ref, baseCommit: mergeBase });
    }
  }
  return { topLevel, bases };
}

function readAtCommit(rootDir, topLevel, commit, absPath) {
  const rel = relative(topLevel, absPath).replaceAll("\\", "/");
  if (rel.startsWith("..")) return null;
  return tryGit(rootDir, ["show", `${commit}:${rel}`]);
}

function checkGrowth(rootDir, baselineAbs, entries, growthBase, violations) {
  const { topLevel, bases } = resolveGrowthBases(rootDir, growthBase);
  if (bases.length === 0) {
    return { mode: "unavailable", baseRef: null, baseCommit: null, baseEntries: null };
  }
  for (const base of bases) {
    const baseText = readAtCommit(rootDir, topLevel, base.baseCommit, baselineAbs);
    if (baseText !== null) {
      return compareWithBase(rootDir, baselineAbs, entries, base, baseText, violations);
    }
    const scriptAtBase = readAtCommit(
      rootDir,
      topLevel,
      base.baseCommit,
      join(rootDir, SCRIPT_REL),
    );
    if (scriptAtBase !== null) {
      violations.push({
        ruleId: ROUTE_MOCKING_RULES.BASELINE_GREW,
        file: relative(rootDir, baselineAbs).replaceAll("\\", "/"),
        line: 1,
        column: 1,
        key: "baseline-recreated",
        message: `The shrink-only baseline is missing at ${base.baseRef} (${base.baseCommit.slice(0, 12)}) while the lint already existed there; recreating it would let it grow`,
        remediation: REMEDIATION[ROUTE_MOCKING_RULES.BASELINE_GREW],
      });
      return { mode: "git", ...base, baseEntries: null };
    }
  }
  return { mode: "introduced", ...bases[bases.length - 1], baseEntries: null };
}

function compareWithBase(rootDir, baselineAbs, entries, growth, baseText, violations) {
  const baseParsed = parseBaseline(baseText);
  const baseCounts = countBy(baseParsed.entries);
  const used = new Map();
  for (const entry of entries) {
    const id = entryId(entry);
    const n = (used.get(id) ?? 0) + 1;
    used.set(id, n);
    if (n > (baseCounts.get(id) ?? 0)) {
      violations.push({
        ruleId: ROUTE_MOCKING_RULES.BASELINE_GREW,
        file: relative(rootDir, baselineAbs).replaceAll("\\", "/"),
        line: entry.line,
        column: 1,
        key: id,
        message: `Baseline line ${entry.line} is not present at ${growth.baseRef} (${growth.baseCommit.slice(0, 12)}); the list may only shrink`,
        remediation: REMEDIATION[ROUTE_MOCKING_RULES.BASELINE_GREW],
      });
    }
  }
  return { mode: "git", ...growth, baseEntries: baseParsed.entries.length };
}

export function scanRouteMocking(options = {}) {
  const rawRoot = resolve(options.rootDir ?? fileURLToPath(new URL("..", import.meta.url)));
  if (!statSync(rawRoot).isDirectory()) {
    throw new Error(`lint-e2e-route-mocking: target is not a directory: ${rawRoot}`);
  }
  const rootDir = realpathSync(rawRoot);
  const baselineInput = options.baselinePath ?? DEFAULT_BASELINE_REL;
  const baselineAbs = isAbsolute(baselineInput) ? baselineInput : join(rootDir, baselineInput);
  const baselineRel = relative(rootDir, baselineAbs).replaceAll("\\", "/");

  const files = [];
  for (const sub of SCAN_ROOTS) walkDirectory(rootDir, join(rootDir, sub), files);

  const occurrences = [];
  const violations = [];
  for (const { fullPath, relPosix } of files) {
    const scanned = scanSourceForRouteMocking(readFileSync(fullPath, "utf8"), relPosix);
    occurrences.push(...scanned.occurrences);
    for (const err of scanned.parseErrors) violations.push(err);
  }

  let baselineText = "";
  try {
    baselineText = readFileSync(baselineAbs, "utf8");
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
    violations.push({
      ruleId: ROUTE_MOCKING_RULES.BASELINE_MALFORMED,
      file: baselineRel,
      line: 1,
      column: 1,
      key: "baseline-missing",
      message:
        "The shrink-only baseline file is missing; it may be emptied line by line but not deleted",
      remediation: REMEDIATION[ROUTE_MOCKING_RULES.BASELINE_MALFORMED],
    });
  }
  const parsed = parseBaseline(baselineText);
  for (const err of parsed.errors) {
    violations.push({
      ruleId: ROUTE_MOCKING_RULES.BASELINE_MALFORMED,
      file: baselineRel,
      line: err.line,
      column: 1,
      key: err.text,
      message: `Malformed baseline line ${err.line}: ${JSON.stringify(err.text)}`,
      remediation: REMEDIATION[ROUTE_MOCKING_RULES.BASELINE_MALFORMED],
    });
  }

  const baselineCounts = countBy(parsed.entries);
  const seen = new Map();
  for (const occ of occurrences) {
    const id = entryId(occ);
    const n = (seen.get(id) ?? 0) + 1;
    seen.set(id, n);
    if (n > (baselineCounts.get(id) ?? 0)) {
      violations.push({
        ...occ,
        message: `New /api/ route mocking \`${occ.key}\` is not in the shrink-only baseline ${baselineRel}`,
        remediation: REMEDIATION[occ.ruleId],
      });
    }
  }
  const remaining = new Map(seen);
  for (const entry of parsed.entries) {
    const id = entryId(entry);
    const left = remaining.get(id) ?? 0;
    if (left > 0) {
      remaining.set(id, left - 1);
      continue;
    }
    violations.push({
      ruleId: ROUTE_MOCKING_RULES.STALE_ENTRY,
      file: baselineRel,
      line: entry.line,
      column: 1,
      key: id,
      message: `Baseline line ${entry.line} lists \`${entry.key}\` in ${entry.file}, which no longer occurs`,
      remediation: REMEDIATION[ROUTE_MOCKING_RULES.STALE_ENTRY],
    });
  }

  const growth = checkGrowth(rootDir, baselineAbs, parsed.entries, options.growthBase, violations);

  const sorted = sortByPosition(violations);
  const byRule = {};
  for (const v of sorted) byRule[v.ruleId] = (byRule[v.ruleId] ?? 0) + 1;

  return {
    ok: sorted.length === 0,
    root: rootDir,
    scannedFiles: files.length,
    baseline: { path: baselineRel, entries: parsed.entries.length },
    growth: {
      mode: growth.mode,
      baseRef: growth.baseRef,
      baseCommit: growth.baseCommit,
      baseEntries: growth.baseEntries,
    },
    occurrences: sortByPosition(occurrences),
    summary: { total: sorted.length, byRule },
    violations: sorted,
  };
}

function parseCliArgs(argv) {
  let rootDir = fileURLToPath(new URL("..", import.meta.url));
  let json = false;
  let printBaseline = false;
  let growthBase = null;
  let baselinePath = null;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--json") {
      json = true;
    } else if (arg === "--print-baseline") {
      printBaseline = true;
    } else if (arg === "--root" || arg === "--base" || arg === "--baseline") {
      const next = argv[i + 1];
      if (!next || next.startsWith("-")) {
        throw new Error(`Missing value for ${arg}`);
      }
      if (arg === "--root") rootDir = resolve(next);
      if (arg === "--base") growthBase = next;
      if (arg === "--baseline") baselinePath = resolve(next);
      i += 1;
    } else {
      throw new Error(`Unknown CLI option: ${arg}`);
    }
  }

  return { rootDir, json, printBaseline, growthBase, baselinePath };
}

function formatHumanReport(report) {
  const head = `${report.scannedFiles} files scanned, ${report.occurrences.length} listed /api/ interception(s), baseline=${report.baseline.path} (${report.baseline.entries} entries), growth=${report.growth.mode}${report.growth.baseRef ? `@${report.growth.baseRef}` : ""}`;
  if (report.violations.length === 0) {
    return `lint-e2e-route-mocking: OK (${head}, 0 violations)`;
  }
  const lines = [
    `lint-e2e-route-mocking: FAILED (${report.violations.length} violation(s); ${head})`,
  ];
  for (const v of report.violations) {
    lines.push(`  [${v.ruleId}] ${v.file}:${v.line}:${v.column} — ${v.message}`);
    lines.push(`    Hint: ${v.remediation}`);
  }
  return lines.join("\n");
}

function isCliEntrypoint() {
  const invoked = process.argv[1];
  if (!invoked) return false;
  try {
    return resolve(invoked) === resolve(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}

if (isCliEntrypoint()) {
  try {
    const cli = parseCliArgs(process.argv.slice(2));
    const report = scanRouteMocking({
      rootDir: cli.rootDir,
      growthBase: cli.growthBase,
      baselinePath: cli.baselinePath ?? undefined,
    });
    if (cli.printBaseline) {
      process.stdout.write(formatBaseline(report.occurrences));
      process.exit(0);
    }
    if (cli.json) {
      process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
    } else if (report.ok) {
      process.stdout.write(`${formatHumanReport(report)}\n`);
    } else {
      process.stderr.write(`${formatHumanReport(report)}\n`);
    }
    process.exit(report.ok ? 0 : 1);
  } catch (error) {
    process.stderr.write(
      `lint-e2e-route-mocking: ${error instanceof Error ? error.message : String(error)}\n`,
    );
    process.exit(2);
  }
}
