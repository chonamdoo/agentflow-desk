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
const SKIP_DIRS = new Set(["node_modules", ".git", "test-results", "playwright-report"]);
const ROUTE_METHODS = new Set(["route", "routeWebSocket"]);
const HAR_METHODS = new Set(["routeFromHAR"]);
const INTERCEPT_MEMBERS = new Set([...ROUTE_METHODS, ...HAR_METHODS]);
const LOCAL_HOSTS = new Set(["localhost", "0.0.0.0", "[::1]", "::1", "[::]"]);
const GLOBAL_OBJECTS = new Set(["window", "globalThis", "self", "global"]);
const PLAYWRIGHT_RECEIVER = /(?:page|context|ctx)$/i;
const FUNCTION_TYPES = new Set(["ArrowFunctionExpression", "FunctionExpression"]);
const STATIC_EXTENSIONS = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "svg",
  "webp",
  "avif",
  "ico",
  "bmp",
  "woff",
  "woff2",
  "ttf",
  "otf",
  "eot",
  "css",
  "map",
  "mp3",
  "mp4",
  "webm",
  "wav",
  "ogg",
]);
const CDP_INTERCEPT_METHODS = new Set([
  "Fetch.enable",
  "Fetch.fulfillRequest",
  "Fetch.continueRequest",
  "Fetch.failRequest",
  "Network.setRequestInterception",
]);
const OVERRIDDEN_GLOBALS = new Set(["fetch", "XMLHttpRequest"]);
const EXPR_WRAPPERS = new Set([
  "ParenthesizedExpression",
  "TSNonNullExpression",
  "TSAsExpression",
  "TSSatisfiesExpression",
  "TSTypeAssertion",
]);
const API_SEGMENT_IN_GLOB = /\/api(?:[/*?{]|$)/i;
const API_WORD_IN_REGEX = /(?:^|[^a-z])api(?:[^a-z]|$)/i;
const STATIC_EXT_ALTERNATIVES = [...STATIC_EXTENSIONS].join("|");
const STATIC_EXT_TAIL_IN_REGEX = new RegExp(
  `(\\\\+)\\.(?:(?:${STATIC_EXT_ALTERNATIVES})|\\(\\?:(?:${STATIC_EXT_ALTERNATIVES})(?:\\|(?:${STATIC_EXT_ALTERNATIVES}))*\\))\\$$`,
  "i",
);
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

function memberMethodName(callee, constStrings = null) {
  const member = unwrapExpr(callee);
  if (member?.type !== "MemberExpression") return null;
  const prop = member.property;
  if (!member.computed && prop?.type === "Identifier") return prop.name;
  if (member.computed && prop?.type === "Identifier" && constStrings) {
    return constStrings.get(prop.name) ?? null;
  }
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

function tailName(source, node) {
  const target = unwrapExpr(node);
  if (!target) return "";
  if (target.type === "Identifier") return target.name;
  if (target.type === "ThisExpression") return "this";
  if (target.type === "MemberExpression" && !target.computed) return target.property?.name ?? "";
  return normalizeText(sliceOf(source, target));
}

function collectLocalFunctions(ast) {
  const names = new Set();
  walkWithAncestors(ast, (node) => {
    if (node.type === "FunctionDeclaration" && node.id?.name) names.add(node.id.name);
    if (
      node.type === "VariableDeclarator" &&
      node.id?.type === "Identifier" &&
      FUNCTION_TYPES.has(unwrapExpr(node.init)?.type)
    ) {
      names.add(node.id.name);
    }
  });
  return names;
}

function isInspectableScript(node, localFunctions) {
  const target = unwrapExpr(node);
  if (FUNCTION_TYPES.has(target?.type)) return true;
  return target?.type === "Identifier" && localFunctions.has(target.name);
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

function externalHostOf(glob) {
  const match = /^(?:https?|wss?):\/\/([^/]+)(?:\/|$)/i.exec(glob);
  if (!match || /[*?{}[\]]/.test(match[1])) return null;
  const host = match[1].replace(/:\d+$/, "").toLowerCase();
  const local = LOCAL_HOSTS.has(host) || /^127\./.test(host) || host.endsWith(".localhost");
  return local ? null : host;
}

function isStaticAssetGlob(glob) {
  if (API_SEGMENT_IN_GLOB.test(glob)) return false;
  const lastSegment = glob.slice(glob.lastIndexOf("/") + 1);
  const ext = /\.(\{[a-z0-9,]+\}|[a-z0-9]+)$/i.exec(lastSegment)?.[1];
  if (!ext) return false;
  const options = ext.startsWith("{") ? ext.slice(1, -1).split(",") : [ext];
  return options.every((option) => STATIC_EXTENSIONS.has(option.toLowerCase()));
}

function globTargetsApi(glob) {
  return externalHostOf(glob) === null && !isStaticAssetGlob(glob);
}

function regexTargetsApi(pattern) {
  if (API_WORD_IN_REGEX.test(pattern)) return true;
  const tail = STATIC_EXT_TAIL_IN_REGEX.exec(pattern);
  if (!tail || tail[1].length % 2 === 0) return true;
  return pattern.slice(0, tail.index).includes("|");
}

function classifyRouteCall(node, constStrings) {
  const method = memberMethodName(node.callee, constStrings);
  if (!method) return null;
  if (HAR_METHODS.has(method)) return { method, targetsApi: true };
  if (!ROUTE_METHODS.has(method)) return null;
  const arg = unwrapExpr(node.arguments?.[0]);
  if (!arg) return { method, targetsApi: true };
  if (arg.type === "Literal" && arg.regex) {
    return { method, targetsApi: regexTargetsApi(arg.regex.pattern) };
  }
  const glob = staticStringOf(arg, constStrings);
  if (glob === null) return { method, targetsApi: true };
  return { method, targetsApi: globTargetsApi(glob) };
}

function isDirectCallee(node, ancestors) {
  let child = node;
  for (let i = ancestors.length - 1; i >= 0; i -= 1) {
    const parent = ancestors[i];
    if (EXPR_WRAPPERS.has(parent.type) && parent.expression === child) {
      child = parent;
      continue;
    }
    return parent.type === "CallExpression" && parent.callee === child;
  }
  return false;
}

function looksLikeRouteFulfill(node, source) {
  const member = unwrapExpr(node.callee);
  if (/route$/i.test(tailName(source, member.object))) return true;
  return unwrapExpr(node.arguments?.[0])?.type === "ObjectExpression";
}

function isGlobalObject(source, node) {
  return GLOBAL_OBJECTS.has(tailName(source, node));
}

function overrideTarget(node, source, constStrings, localFunctions) {
  if (node.type === "AssignmentExpression") {
    const left = unwrapExpr(node.left);
    const leftText = sliceOf(source, node.left);
    const overridesGlobal =
      (left?.type === "Identifier" && OVERRIDDEN_GLOBALS.has(left.name)) ||
      (left?.type === "MemberExpression" &&
        OVERRIDDEN_GLOBALS.has(memberMethodName(left, constStrings)) &&
        isGlobalObject(source, left.object));
    if (overridesGlobal || leftText.includes("XMLHttpRequest")) {
      return `override ${normalizeText(leftText)} =`;
    }
    return null;
  }
  if (node.type !== "CallExpression") return null;
  const method = memberMethodName(node.callee, constStrings);
  const target = node.arguments?.[0];
  if (method === "defineProperty" && target && isGlobalObject(source, target)) {
    const prop = staticStringOf(node.arguments?.[1], constStrings);
    if (prop === null || OVERRIDDEN_GLOBALS.has(prop)) {
      return `override ${normalizeText(sliceOf(source, node.callee))}(${normalizeText(sliceOf(source, target))})`;
    }
  }
  if (method === "assign" && target && isGlobalObject(source, target)) {
    return `override ${normalizeText(sliceOf(source, node.callee))}(${normalizeText(sliceOf(source, target))})`;
  }
  if (method === "addInitScript" && !isInspectableScript(target, localFunctions)) {
    return `opaque ${normalizeText(sliceOf(source, node.callee))}(${target ? normalizeText(sliceOf(source, target)) : ""})`;
  }
  return null;
}

function cdpMethodOf(node, ancestors, constStrings) {
  if (
    node.type !== "Literal" &&
    node.type !== "TemplateLiteral" &&
    node.type !== "BinaryExpression"
  ) {
    return null;
  }
  const parent = ancestors[ancestors.length - 1];
  if (parent?.type === "TemplateLiteral") return null;
  if (parent?.type === "BinaryExpression" && parent.operator === "+") return null;
  const value = staticStringOf(node, constStrings);
  return CDP_INTERCEPT_METHODS.has(value) ? value : null;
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
    if (info) return info.targetsApi ? { scope: info.key, inRoute: true } : null;
  }
  for (let i = ancestors.length - 1; i >= 0; i -= 1) {
    const label = functionLabel(ancestors[i], ancestors[i - 1]);
    if (label) return { scope: `${label}()`, inRoute: false };
  }
  return { scope: "<module>", inRoute: false };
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
  const localFunctions = collectLocalFunctions(program);
  const routeInfo = new Map();
  walkWithAncestors(program, (node) => {
    if (node.type !== "CallExpression") return;
    const info = classifyRouteCall(node, constStrings);
    if (info) routeInfo.set(node, { ...info, key: routeCallKey(source, node) });
  });

  const occurrences = [];
  const record = (ruleId, node, key) => {
    const pos = positionAt(source, node.start);
    occurrences.push({ ruleId, file, line: pos.line, column: pos.column, key });
  };
  const INTERCEPT = ROUTE_MOCKING_RULES.API_ROUTE_INTERCEPT;
  walkWithAncestors(program, (node, ancestors) => {
    if (node.type === "MemberExpression") {
      const name = memberMethodName(node, constStrings);
      if (
        INTERCEPT_MEMBERS.has(name) &&
        !isDirectCallee(node, ancestors) &&
        PLAYWRIGHT_RECEIVER.test(tailName(source, node.object))
      ) {
        record(INTERCEPT, node, `${normalizeText(sliceOf(source, node))} (indirect)`);
      }
      return;
    }
    if (node.type === "ObjectPattern") {
      const parent = ancestors[ancestors.length - 1];
      const from =
        parent?.type === "VariableDeclarator" && parent.id === node
          ? parent.init
          : parent?.type === "AssignmentExpression" && parent.left === node
            ? parent.right
            : null;
      if (!from || !PLAYWRIGHT_RECEIVER.test(tailName(source, from))) return;
      for (const prop of node.properties ?? []) {
        const keyName = prop.type === "Property" && !prop.computed ? prop.key?.name : null;
        if (INTERCEPT_MEMBERS.has(keyName)) {
          record(INTERCEPT, prop, `{ ${keyName} } (destructured)`);
        }
      }
      return;
    }
    const cdp = cdpMethodOf(node, ancestors, constStrings);
    if (cdp) {
      record(INTERCEPT, node, `cdp ${cdp}`);
      return;
    }
    if (node.type !== "CallExpression" && node.type !== "AssignmentExpression") return;
    const override = overrideTarget(node, source, constStrings, localFunctions);
    if (override) {
      record(INTERCEPT, node, override);
      return;
    }
    if (node.type !== "CallExpression") return;
    const info = routeInfo.get(node);
    if (info?.targetsApi) {
      record(INTERCEPT, node, info.key);
      return;
    }
    if (memberMethodName(node.callee, constStrings) !== "fulfill") return;
    const scoped = fulfillScope(ancestors, routeInfo);
    if (!scoped) return;
    if (!scoped.inRoute && !looksLikeRouteFulfill(node, source)) return;
    record(
      ROUTE_MOCKING_RULES.API_ROUTE_FULFILL,
      node,
      `${normalizeText(sliceOf(source, node.callee))} @ ${scoped.scope}`,
    );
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

function entryKind(entry, fullPath) {
  if (entry.isDirectory()) return "dir";
  if (entry.isFile()) return "file";
  if (!entry.isSymbolicLink()) return null;
  try {
    const stats = statSync(fullPath);
    if (stats.isDirectory()) return "dir";
    return stats.isFile() ? "file" : null;
  } catch {
    return null;
  }
}

function walkDirectory(rootDir, currentDir, out, visited = new Set()) {
  let realDir;
  let entries;
  try {
    realDir = realpathSync(currentDir);
    entries = readdirSync(currentDir, { withFileTypes: true });
  } catch (error) {
    if (error?.code === "ENOENT") return;
    throw error;
  }
  if (visited.has(realDir)) return;
  if (realDir !== rootDir && !realDir.startsWith(`${rootDir}/`)) return;
  visited.add(realDir);
  entries.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  for (const entry of entries) {
    const fullPath = join(currentDir, entry.name);
    const kind = entryKind(entry, fullPath);
    if (kind === "dir") {
      if (!SKIP_DIRS.has(entry.name)) walkDirectory(rootDir, fullPath, out, visited);
      continue;
    }
    if (kind !== "file") continue;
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

function resolveGrowthBase(rootDir, explicitBase) {
  const topRaw = tryGit(rootDir, ["rev-parse", "--show-toplevel"]);
  if (topRaw === null) {
    if (explicitBase) throw new Error(`--base ${explicitBase} requires a git repository`);
    return { topLevel: null, base: null };
  }
  const topLevel = realpathSync(topRaw.replace(/[\r\n]+$/, ""));
  const ref = explicitBase ?? DEFAULT_GROWTH_BASE;
  validateRef(ref);
  const commit = (
    tryGit(rootDir, ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`]) ?? ""
  ).trim();
  const mergeBase =
    commit.length === 0
      ? ""
      : ref === "HEAD"
        ? commit
        : (tryGit(rootDir, ["merge-base", "HEAD", commit]) ?? "").trim();
  if (mergeBase.length === 0) {
    if (explicitBase) throw new Error(`Unknown --base ref: ${explicitBase}`);
    return { topLevel, base: null, ref };
  }
  return { topLevel, base: { baseRef: ref, baseCommit: mergeBase } };
}

function scanAtCommit(topLevel, rootDir, commit) {
  const rootRel = relative(topLevel, rootDir).replaceAll("\\", "/");
  const prefix = rootRel.length > 0 ? `${rootRel}/` : "";
  const listing =
    tryGit(topLevel, [
      "ls-tree",
      "-r",
      "-z",
      commit,
      "--",
      ...SCAN_ROOTS.map((root) => `${prefix}${root}`),
    ]) ?? "";
  const occurrences = [];
  for (const record of listing.split("\0")) {
    const tab = record.indexOf("\t");
    if (tab < 0) continue;
    const [mode, type] = record.slice(0, tab).split(" ");
    const path = record.slice(tab + 1);
    if (type !== "blob" || mode === "120000" || !path.startsWith(prefix)) continue;
    const relPosix = path.slice(prefix.length);
    if (!isScannedFile(relPosix)) continue;
    const content = tryGit(topLevel, ["show", `${commit}:${path}`]);
    if (content === null) continue;
    occurrences.push(...scanSourceForRouteMocking(content, relPosix).occurrences);
  }
  return occurrences;
}

function readAtCommit(rootDir, topLevel, commit, absPath) {
  const rel = relative(topLevel, absPath).replaceAll("\\", "/");
  if (rel.startsWith("..")) return null;
  return tryGit(rootDir, ["show", `${commit}:${rel}`]);
}

function growthViolation(rootDir, baselineAbs, line, key, message) {
  return {
    ruleId: ROUTE_MOCKING_RULES.BASELINE_GREW,
    file: relative(rootDir, baselineAbs).replaceAll("\\", "/"),
    line,
    column: 1,
    key,
    message,
    remediation: REMEDIATION[ROUTE_MOCKING_RULES.BASELINE_GREW],
  };
}

function checkGrowth(rootDir, baselineAbs, entries, growthBase, violations) {
  const { topLevel, base, ref } = resolveGrowthBase(rootDir, growthBase);
  if (topLevel === null) {
    return { mode: "unavailable", baseRef: null, baseCommit: null, baseEntries: null };
  }
  if (base === null) {
    violations.push(
      growthViolation(
        rootDir,
        baselineAbs,
        1,
        "growth-base-unresolved",
        `Cannot resolve ${ref} to measure baseline growth; fetch it or pass --base <ref>`,
      ),
    );
    return { mode: "unresolved", baseRef: ref, baseCommit: null, baseEntries: null };
  }
  const baseText = readAtCommit(rootDir, topLevel, base.baseCommit, baselineAbs);
  if (baseText !== null) {
    return compareWithBase(rootDir, baselineAbs, entries, base, baseText, violations, "git");
  }
  const scriptAtBase = readAtCommit(rootDir, topLevel, base.baseCommit, join(rootDir, SCRIPT_REL));
  if (scriptAtBase !== null) {
    violations.push(
      growthViolation(
        rootDir,
        baselineAbs,
        1,
        "baseline-recreated",
        `The shrink-only baseline is missing at ${base.baseRef} (${base.baseCommit.slice(0, 12)}) while the lint already existed there; recreating it would let it grow`,
      ),
    );
    return { mode: "git", ...base, baseEntries: null };
  }
  const occurrencesAtBase = scanAtCommit(topLevel, rootDir, base.baseCommit);
  return compareWithBase(
    rootDir,
    baselineAbs,
    entries,
    base,
    formatBaseline(occurrencesAtBase),
    violations,
    "introduced",
  );
}

function compareWithBase(rootDir, baselineAbs, entries, growth, baseText, violations, mode) {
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
  return { mode, ...growth, baseEntries: baseParsed.entries.length };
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
