import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const DEFAULT_MAX_INLINE_DATA_URI_BYTES = 4_096;
export const MAX_SCAN_FILE_BYTES = 8 * 1024 * 1024;
const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);
const SKIP_DIRS = new Set(["node_modules", "dist", ".git", "__tests__"]);
const TEST_FILE_RE = /(?:\.test|\.spec)\.[A-Za-z0-9]+$|\.d\.mts$|\.d\.cts$|\.d\.ts$/;
const DATA_MEDIA_BASE64_RE =
  /data:(?:image|video)\/[A-Za-z0-9.+-]+(?:;[A-Za-z0-9=._+-]+)*;base64,/i;
const GLOBAL_LISTENER_TARGETS = new Set(["window", "document", "globalThis"]);
const OBSERVER_CONSTRUCTORS = new Set([
  "ResizeObserver",
  "MutationObserver",
  "IntersectionObserver",
]);
const TIME_POLL_CALLS = new Set(["Date.now", "performance.now"]);
const AST_SKIP_KEYS = new Set(["start", "end", "loc", "type", "raw"]);
const TS_TYPE_ONLY_NODES = new Set([
  "TSTypeAnnotation",
  "TSTypeParameterDeclaration",
  "TSTypeParameterInstantiation",
  "TSInterfaceDeclaration",
  "TSTypeAliasDeclaration",
  "TSDeclareFunction",
  "TSModuleDeclaration",
]);

let cachedParseSync = null;

function getAstParseSync() {
  if (cachedParseSync) return cachedParseSync;
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("lint-renderer-memory: rolldown/experimental parseSync unavailable");
  }
  cachedParseSync = rolldownExp.parseSync;
  return cachedParseSync;
}

function parserFilenameFor(relPosix) {
  const ext = extname(relPosix).toLowerCase();
  if (ext === ".tsx" || ext === ".jsx" || ext === ".ts" || ext === ".js") return relPosix;
  if (ext === ".mts" || ext === ".cts") return `${relPosix}.ts`;
  return `${relPosix}.js`;
}

function parseSourceAst(source, relPosix) {
  const result = getAstParseSync()(parserFilenameFor(relPosix), source);
  if (Array.isArray(result.errors) && result.errors.length > 0) {
    const first = result.errors[0];
    const msg = typeof first?.message === "string" ? first.message : "AST parse error";
    throw new Error(`${relPosix}: ${msg}`);
  }
  return result.program;
}

function cmp(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function toPosix(p) {
  return p.replace(/\\/g, "/");
}

function hasControlChars(value) {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

function buildLineStarts(source) {
  const starts = [0];
  for (let i = 0; i < source.length; i += 1) {
    if (source.charCodeAt(i) === 10) {
      starts.push(i + 1);
    }
  }
  return starts;
}

function offsetToLocation(lineStarts, offset) {
  const safeOffset = typeof offset === "number" && offset >= 0 ? offset : 0;
  let lo = 0;
  let hi = lineStarts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if ((lineStarts[mid] ?? 0) <= safeOffset) lo = mid;
    else hi = mid - 1;
  }
  return {
    line: lo + 1,
    column: safeOffset - (lineStarts[lo] ?? 0) + 1,
  };
}

function matchSegment(pattern, value) {
  const pLen = pattern.length;
  const vLen = value.length;
  let pi = 0;
  let vi = 0;
  let starPi = -1;
  let starVi = 0;
  while (vi < vLen) {
    if (pi < pLen && (pattern[pi] === "?" || pattern[pi] === value[vi])) {
      pi += 1;
      vi += 1;
    } else if (pi < pLen && pattern[pi] === "*") {
      starPi = pi;
      starVi = vi;
      pi += 1;
    } else if (starPi !== -1) {
      pi = starPi + 1;
      starVi += 1;
      vi = starVi;
    } else {
      return false;
    }
  }
  while (pi < pLen && pattern[pi] === "*") pi += 1;
  return pi === pLen;
}

export function matchGlob(rawPattern, rawTarget) {
  if (typeof rawPattern !== "string" || typeof rawTarget !== "string") return false;
  const pattern = toPosix(rawPattern.trim()).replace(/^\.\//, "");
  const target = toPosix(rawTarget.trim()).replace(/^\.\//, "");
  if (pattern.length === 0 || target.length === 0) return false;
  const pSegs = pattern.split("/").filter((s) => s.length > 0);
  const tSegs = target.split("/").filter((s) => s.length > 0);
  const pLen = pSegs.length;
  const tLen = tSegs.length;
  const memo = new Int8Array((pLen + 1) * (tLen + 1));

  function dp(pi, ti) {
    const idx = pi * (tLen + 1) + ti;
    if (memo[idx] !== 0) return memo[idx] === 1;
    let res = false;
    if (pi === pLen) {
      res = ti === tLen;
    } else if (pSegs[pi] === "**") {
      res = dp(pi + 1, ti) || (ti < tLen && dp(pi, ti + 1));
    } else if (ti < tLen && matchSegment(pSegs[pi], tSegs[ti])) {
      res = dp(pi + 1, ti + 1);
    }
    memo[idx] = res ? 1 : -1;
    return res;
  }

  return dp(0, 0);
}

function matchesAnyForbidGlob(relPath, globs) {
  if (!globs || globs.length === 0) return false;
  const webRelative = relPath.startsWith("apps/web/src/")
    ? relPath.slice("apps/web/src/".length)
    : relPath;
  for (const glob of globs) {
    if (matchGlob(glob, relPath) || matchGlob(glob, webRelative)) {
      return true;
    }
  }
  return false;
}

function unwrapExpr(node) {
  let cur = node;
  while (cur && typeof cur === "object") {
    if (
      cur.type === "TSAsExpression" ||
      cur.type === "TSSatisfiesExpression" ||
      cur.type === "TSNonNullExpression" ||
      cur.type === "ParenthesizedExpression" ||
      cur.type === "ChainExpression"
    ) {
      cur = cur.expression;
      continue;
    }
    break;
  }
  return cur;
}

function isFunctionNode(node) {
  return (
    node &&
    (node.type === "FunctionDeclaration" ||
      node.type === "FunctionExpression" ||
      node.type === "ArrowFunctionExpression")
  );
}

function getPropertyName(prop) {
  if (!prop) return null;
  if (!prop.computed && prop.type === "Identifier") return prop.name;
  if (prop.type === "Literal" && typeof prop.value === "string") return prop.value;
  return null;
}

function getMemberChain(node) {
  const expr = unwrapExpr(node);
  if (!expr) return null;
  if (expr.type === "Identifier") return expr.name;
  if (expr.type === "MemberExpression") {
    const obj = getMemberChain(expr.object);
    const prop = expr.computed
      ? expr.property?.type === "Literal" && typeof expr.property.value === "string"
        ? expr.property.value
        : null
      : expr.property?.type === "Identifier"
        ? expr.property.name
        : null;
    if (obj && prop) return `${obj}.${prop}`;
  }
  return null;
}

function getCalleeMethodName(callee) {
  const expr = unwrapExpr(callee);
  if (!expr) return null;
  if (expr.type === "Identifier") return expr.name;
  if (expr.type === "MemberExpression" && !expr.computed && expr.property?.type === "Identifier") {
    return expr.property.name;
  }
  return null;
}

function walkAst(node, onEnter, options = {}) {
  if (!node || typeof node !== "object") return;
  if (TS_TYPE_ONLY_NODES.has(node.type)) return;
  const control = onEnter(node);
  if (control === false) return;
  for (const key of Object.keys(node)) {
    if (AST_SKIP_KEYS.has(key)) continue;
    const child = node[key];
    if (!child) continue;
    if (Array.isArray(child)) {
      for (const item of child) {
        if (item && typeof item === "object" && typeof item.type === "string") {
          if (options.stopAtFunctions && isFunctionNode(item)) continue;
          walkAst(item, onEnter, options);
        }
      }
    } else if (typeof child === "object" && typeof child.type === "string") {
      if (options.stopAtFunctions && isFunctionNode(child)) continue;
      walkAst(child, onEnter, options);
    }
  }
}

function collectReactImportBindings(program) {
  const reactNamespaces = new Set(["React"]);
  const hookAliases = {
    useEffect: new Set(["useEffect"]),
    useLayoutEffect: new Set(["useLayoutEffect"]),
    useMemo: new Set(["useMemo"]),
    useCallback: new Set(["useCallback"]),
    useState: new Set(["useState"]),
  };
  for (const stmt of program.body ?? []) {
    if (stmt.type !== "ImportDeclaration") continue;
    const src = stmt.source?.value;
    if (src !== "react") continue;
    for (const spec of stmt.specifiers ?? []) {
      if (spec.type === "ImportDefaultSpecifier" || spec.type === "ImportNamespaceSpecifier") {
        if (spec.local?.name) reactNamespaces.add(spec.local.name);
      } else if (spec.type === "ImportSpecifier") {
        const imported = spec.imported?.name ?? spec.imported?.value;
        const local = spec.local?.name;
        if (imported && local && Object.hasOwn(hookAliases, imported)) {
          hookAliases[imported].add(local);
        }
      }
    }
  }
  return { reactNamespaces, hookAliases };
}

function resolveReactHookKind(callee, bindings) {
  const expr = unwrapExpr(callee);
  if (!expr) return null;
  if (expr.type === "Identifier") {
    for (const [kind, names] of Object.entries(bindings.hookAliases)) {
      if (names.has(expr.name)) return kind;
    }
    return null;
  }
  if (expr.type === "MemberExpression" && !expr.computed && expr.property?.type === "Identifier") {
    const obj = unwrapExpr(expr.object);
    if (
      obj?.type === "Identifier" &&
      bindings.reactNamespaces.has(obj.name) &&
      Object.hasOwn(bindings.hookAliases, expr.property.name)
    ) {
      return expr.property.name;
    }
  }
  return null;
}

function hasObjectBooleanProp(argNode, propName) {
  const expr = unwrapExpr(argNode);
  if (expr?.type !== "ObjectExpression") return false;
  for (const prop of expr.properties ?? []) {
    if (prop.type !== "Property") continue;
    const key = getPropertyName(prop.key);
    if (key === propName) {
      const val = unwrapExpr(prop.value);
      if (val?.type === "Literal" && val.value === true) return true;
    }
  }
  return false;
}

function hasObjectProp(argNode, propName) {
  const expr = unwrapExpr(argNode);
  if (expr?.type !== "ObjectExpression") return false;
  for (const prop of expr.properties ?? []) {
    if (prop.type !== "Property") continue;
    if (getPropertyName(prop.key) === propName) return true;
  }
  return false;
}

function classifyEffectResource(node) {
  if (node.type === "CallExpression") {
    const chain = getMemberChain(node.callee);
    if (
      chain === "setInterval" ||
      chain === "window.setInterval" ||
      chain === "globalThis.setInterval"
    ) {
      return { resource: "setInterval", expectedCleanups: ["clearInterval"], node };
    }
    const method = getCalleeMethodName(node.callee);
    if (method === "addEventListener" && node.callee.type === "MemberExpression") {
      const optsArg = node.arguments?.[2];
      if (hasObjectBooleanProp(optsArg, "once")) return null;
      return {
        resource: "addEventListener",
        expectedCleanups: ["removeEventListener", "abort"],
        hasSignal: hasObjectProp(optsArg, "signal"),
        node,
      };
    }
  }
  if (node.type === "NewExpression") {
    const chain = getMemberChain(node.callee);
    const ctorName = chain?.split(".").pop() ?? "";
    if (OBSERVER_CONSTRUCTORS.has(ctorName)) {
      return { resource: `new ${ctorName}`, expectedCleanups: ["disconnect", "unobserve"], node };
    }
    if (ctorName === "WebSocket") {
      return { resource: "new WebSocket", expectedCleanups: ["close"], node };
    }
  }
  return null;
}

function unwrapComponentFunction(node) {
  const expr = unwrapExpr(node);
  if (!expr) return null;
  if (isFunctionNode(expr)) return expr;
  if (expr.type === "CallExpression") {
    const method = getCalleeMethodName(expr.callee);
    if (method === "memo" || method === "forwardRef") {
      return unwrapComponentFunction(expr.arguments?.[0]);
    }
  }
  return null;
}

function collectCleanupSignals(expr) {
  const unwrapped = unwrapExpr(expr);
  if (!unwrapped) return { kind: "none", calls: new Set() };
  if (
    unwrapped.type === "Literal" ||
    unwrapped.type === "ObjectExpression" ||
    unwrapped.type === "ArrayExpression" ||
    unwrapped.type === "NewExpression" ||
    unwrapped.type === "TemplateLiteral"
  ) {
    return { kind: "none", calls: new Set() };
  }
  if (unwrapped.type === "Identifier") {
    if (unwrapped.name === "undefined") return { kind: "none", calls: new Set() };
    return { kind: "delegated", calls: new Set([unwrapped.name]) };
  }
  if (unwrapped.type === "CallExpression" || unwrapped.type === "MemberExpression") {
    return { kind: "delegated", calls: new Set() };
  }
  if (unwrapped.type === "ConditionalExpression") {
    const left = collectCleanupSignals(unwrapped.consequent);
    const right = collectCleanupSignals(unwrapped.alternate);
    if (left.kind === "none" && right.kind === "none") return { kind: "none", calls: new Set() };
    const merged = new Set([...left.calls, ...right.calls]);
    const kind =
      left.kind === "delegated" || right.kind === "delegated"
        ? "delegated"
        : left.kind === "inline_with_helper" || right.kind === "inline_with_helper"
          ? "inline_with_helper"
          : "inline";
    return { kind, calls: merged };
  }
  if (unwrapped.type === "LogicalExpression") {
    return collectCleanupSignals(unwrapped.right);
  }
  if (!isFunctionNode(unwrapped)) {
    return { kind: "none", calls: new Set() };
  }
  if (unwrapped.body?.type === "BlockStatement" && unwrapped.body.body.length === 0) {
    return { kind: "empty_fn", calls: new Set() };
  }
  const calls = new Set();
  let hasDelegatedHelperCall = false;
  walkAst(unwrapped.body, (n) => {
    if (n.type === "CallExpression") {
      const method = getCalleeMethodName(n.callee);
      const chain = getMemberChain(n.callee);
      if (method) calls.add(method);
      if (chain) calls.add(chain);
      if (
        method &&
        method !== "setState" &&
        !method.startsWith("set") &&
        method !== "clearInterval" &&
        method !== "removeEventListener" &&
        method !== "disconnect" &&
        method !== "unobserve" &&
        method !== "close" &&
        method !== "abort"
      ) {
        hasDelegatedHelperCall = true;
      }
    }
  });
  return {
    kind: hasDelegatedHelperCall ? "inline_with_helper" : "inline",
    calls,
  };
}

function analyzeEffectCall(callNode, relPath, lineStarts, violations) {
  const cb = unwrapExpr(callNode.arguments?.[0]);
  if (!cb || !isFunctionNode(cb)) return;
  const registrations = [];
  const cleanupReturns = [];

  walkAst(
    cb.body,
    (node) => {
      if (node.type === "ReturnStatement") {
        cleanupReturns.push(collectCleanupSignals(node.argument));
        return false;
      }
      const reg = classifyEffectResource(node);
      if (reg) registrations.push(reg);
      return true;
    },
    { stopAtFunctions: true },
  );

  if (registrations.length === 0) return;

  if (cb.async) {
    for (const reg of registrations) {
      const loc = offsetToLocation(lineStarts, reg.node.start);
      violations.push({
        ruleId: "uncleaned-effect-resource",
        file: relPath,
        line: loc.line,
        column: loc.column,
        message: `${reg.resource} registered inside an async effect callback cannot return a cleanup function`,
        hint: "Use a synchronous effect callback with an inner async IIFE and return a cleanup function.",
      });
    }
    return;
  }

  const activeCleanups = cleanupReturns.filter((c) => c.kind !== "none" && c.kind !== "empty_fn");
  for (const reg of registrations) {
    if (activeCleanups.length === 0) {
      const loc = offsetToLocation(lineStarts, reg.node.start);
      violations.push({
        ruleId: "uncleaned-effect-resource",
        file: relPath,
        line: loc.line,
        column: loc.column,
        message: `${reg.resource} inside effect has no cleanup return function`,
        hint: `Return a cleanup function invoking ${reg.expectedCleanups.join(" or ")}.`,
      });
      continue;
    }
    const satisfied = activeCleanups.some((cleanup) => {
      if (cleanup.kind === "delegated" || cleanup.kind === "inline_with_helper") return true;
      return reg.expectedCleanups.some((expected) => cleanup.calls.has(expected));
    });
    if (!satisfied) {
      const loc = offsetToLocation(lineStarts, reg.node.start);
      violations.push({
        ruleId: "uncleaned-effect-resource",
        file: relPath,
        line: loc.line,
        column: loc.column,
        message: `${reg.resource} inside effect is not torn down by the returned cleanup function`,
        hint: `Invoke ${reg.expectedCleanups.join(" or ")} in the effect cleanup return.`,
      });
    }
  }
}

function collectObjectUrlAliases(scopeNode) {
  const createAliases = new Set();
  const revokeAliases = new Set();
  walkAst(scopeNode, (node) => {
    if (node.type !== "VariableDeclarator") return;
    const initChain = getMemberChain(node.init);
    if (initChain !== "URL" && initChain !== "window.URL" && initChain !== "globalThis.URL") return;
    if (node.id?.type !== "ObjectPattern") return;
    for (const prop of node.id.properties ?? []) {
      if (prop.type !== "Property") continue;
      const key = getPropertyName(prop.key);
      const localName = prop.value?.type === "Identifier" ? prop.value.name : null;
      if (key === "createObjectURL" && localName) createAliases.add(localName);
      if (key === "revokeObjectURL" && localName) revokeAliases.add(localName);
    }
  });
  return { createAliases, revokeAliases };
}

function isObjectUrlCall(node, targetMethod, aliases) {
  if (node.type !== "CallExpression") return false;
  const chain = getMemberChain(node.callee);
  if (
    chain === `URL.${targetMethod}` ||
    chain === `window.URL.${targetMethod}` ||
    chain === `globalThis.URL.${targetMethod}` ||
    chain === `webkitURL.${targetMethod}`
  ) {
    return true;
  }
  const expr = unwrapExpr(node.callee);
  return expr?.type === "Identifier" && aliases.has(expr.name);
}

function isComponentOrHookFunction(node, assignedName) {
  const name = node.id?.name ?? assignedName ?? "";
  if (/^use[A-Z]/.test(name)) return true;
  if (/^[A-Z]/.test(name)) {
    let returnsJsx = false;
    walkAst(
      node.body,
      (child) => {
        if (child.type === "JSXElement" || child.type === "JSXFragment") {
          returnsJsx = true;
          return false;
        }
        return true;
      },
      { stopAtFunctions: false },
    );
    return returnsJsx;
  }
  return false;
}

function analyzeObjectUrlLeaks(program, relPath, lineStarts, violations) {
  const moduleAliases = collectObjectUrlAliases(program);
  let moduleHasRevoke = false;
  walkAst(program, (n) => {
    if (isObjectUrlCall(n, "revokeObjectURL", moduleAliases.revokeAliases)) {
      moduleHasRevoke = true;
      return false;
    }
    return true;
  });

  const componentChecked = new Set();
  const visitTopLevelOrComponent = (fnNode, assignedName) => {
    if (!isComponentOrHookFunction(fnNode, assignedName)) return;
    const localAliases = collectObjectUrlAliases(fnNode);
    const createNames = new Set([...moduleAliases.createAliases, ...localAliases.createAliases]);
    const revokeNames = new Set([...moduleAliases.revokeAliases, ...localAliases.revokeAliases]);
    const creates = [];
    let hasLocalRevoke = false;
    walkAst(fnNode.body, (n) => {
      if (isObjectUrlCall(n, "createObjectURL", createNames)) {
        creates.push(n);
        componentChecked.add(n);
      } else if (isObjectUrlCall(n, "revokeObjectURL", revokeNames)) {
        hasLocalRevoke = true;
      }
    });
    if (creates.length > 0 && !hasLocalRevoke) {
      for (const call of creates) {
        const loc = offsetToLocation(lineStarts, call.start);
        violations.push({
          ruleId: "unrevoked-object-url",
          file: relPath,
          line: loc.line,
          column: loc.column,
          message:
            "URL.createObjectURL called without a matching URL.revokeObjectURL in the same component/hook scope",
          hint: "Revoke created object URLs in an effect cleanup or use TrackedObjectUrlRegistry.",
        });
      }
    }
  };

  walkAst(program, (node) => {
    if (node.type === "FunctionDeclaration") {
      visitTopLevelOrComponent(node, node.id?.name);
    } else if (node.type === "VariableDeclarator" && node.id?.type === "Identifier") {
      const compFn = unwrapComponentFunction(node.init);
      if (compFn) {
        visitTopLevelOrComponent(compFn, node.id.name);
      }
    }
  });

  walkAst(program, (node) => {
    if (componentChecked.has(node)) return;
    if (isObjectUrlCall(node, "createObjectURL", moduleAliases.createAliases) && !moduleHasRevoke) {
      const loc = offsetToLocation(lineStarts, node.start);
      violations.push({
        ruleId: "unrevoked-object-url",
        file: relPath,
        line: loc.line,
        column: loc.column,
        message:
          "URL.createObjectURL called without a matching URL.revokeObjectURL in module scope",
        hint: "Pair every URL.createObjectURL call with URL.revokeObjectURL on disposal.",
      });
    }
  });
}

function staticDataUriPayloadLength(node) {
  const expr = unwrapExpr(node);
  if (!expr) return null;
  if (expr.type === "Literal" && typeof expr.value === "string") {
    const m = DATA_MEDIA_BASE64_RE.exec(expr.value);
    if (!m) return null;
    return expr.value.length - (m.index + m[0].length);
  }
  if (expr.type === "TemplateLiteral" && (expr.expressions?.length ?? 0) === 0) {
    const raw = (expr.quasis ?? []).map((q) => q.value?.cooked ?? q.value?.raw ?? "").join("");
    const m = DATA_MEDIA_BASE64_RE.exec(raw);
    if (!m) return null;
    return raw.length - (m.index + m[0].length);
  }
  return null;
}

function isDynamicMediaBase64Expr(node) {
  const expr = unwrapExpr(node);
  if (!expr) return false;
  if (expr.type === "TemplateLiteral" && (expr.expressions?.length ?? 0) > 0) {
    const combined = (expr.quasis ?? []).map((q) => q.value?.cooked ?? q.value?.raw ?? "").join("");
    return /data:(?:image|video)\//i.test(combined) && /base64,/i.test(combined);
  }
  if (expr.type === "BinaryExpression" && expr.operator === "+") {
    const parts = [];
    const stack = [expr];
    while (stack.length > 0) {
      const cur = unwrapExpr(stack.pop());
      if (!cur) continue;
      if (cur.type === "BinaryExpression" && cur.operator === "+") {
        stack.push(cur.left, cur.right);
      } else if (cur.type === "Literal" && typeof cur.value === "string") {
        parts.push(cur.value);
      }
    }
    const joined = parts.join("");
    return /data:(?:image|video)\//i.test(joined) && /base64,/i.test(joined);
  }
  if (expr.type === "CallExpression" && getCalleeMethodName(expr.callee) === "toDataURL") {
    return true;
  }
  return false;
}

function collectStateSetters(scopeNode, bindings) {
  const setters = new Set();
  walkAst(scopeNode, (node) => {
    if (node.type !== "VariableDeclarator") return;
    const init = unwrapExpr(node.init);
    if (init?.type !== "CallExpression") return;
    if (resolveReactHookKind(init.callee, bindings) !== "useState") return;
    if (node.id?.type === "ArrayPattern") {
      const second = node.id.elements?.[1];
      if (second?.type === "Identifier") setters.add(second.name);
    }
  });
  return setters;
}

function analyzeDataUriStorage(program, bindings, relPath, lineStarts, maxBytes, violations) {
  const stateSetters = collectStateSetters(program, bindings);
  const flaggedDynamicNodes = new Set();

  walkAst(program, (node) => {
    if (node.type === "Literal" || node.type === "TemplateLiteral") {
      const payloadLen = staticDataUriPayloadLength(node);
      if (payloadLen !== null && payloadLen > maxBytes) {
        const loc = offsetToLocation(lineStarts, node.start);
        violations.push({
          ruleId: "large-inline-data-uri",
          file: relPath,
          line: loc.line,
          column: loc.column,
          message: `Inline media base64 data URI payload (${payloadLen} bytes) exceeds ${maxBytes}-byte limit`,
          hint: "Serve large images/videos via object URLs with explicit revocation or static asset URLs.",
        });
      }
    }

    if (node.type === "CallExpression") {
      const hookKind = resolveReactHookKind(node.callee, bindings);
      const calleeExpr = unwrapExpr(node.callee);
      const isStateSetterCall =
        hookKind === "useState" ||
        (calleeExpr?.type === "Identifier" && stateSetters.has(calleeExpr.name));
      if (isStateSetterCall) {
        for (const arg of node.arguments ?? []) {
          if (isDynamicMediaBase64Expr(arg) && !flaggedDynamicNodes.has(arg)) {
            flaggedDynamicNodes.add(arg);
            const loc = offsetToLocation(lineStarts, arg.start);
            violations.push({
              ruleId: "large-inline-data-uri",
              file: relPath,
              line: loc.line,
              column: loc.column,
              message: "Dynamic base64 media data URI stored directly in React state",
              hint: "Store Blob references or managed object URLs instead of unbounded base64 strings in state.",
            });
          }
        }
      }
    }
  });
}

function containsTimePollCall(node) {
  let found = false;
  walkAst(node, (n) => {
    if (n.type === "CallExpression") {
      const chain = getMemberChain(n.callee);
      if (chain && TIME_POLL_CALLS.has(chain)) {
        found = true;
        return false;
      }
    }
    return true;
  });
  return found;
}

function isEmptyLoopBody(body) {
  if (!body) return true;
  if (body.type === "EmptyStatement") return true;
  if (body.type === "BlockStatement" && body.body.length === 0) return true;
  return false;
}

function analyzeBusyLoops(program, relPath, lineStarts, violations) {
  walkAst(program, (node) => {
    if (node.type === "WhileStatement" || node.type === "DoWhileStatement") {
      const test = unwrapExpr(node.test);
      const isInfiniteTest = test?.type === "Literal" && test.value === true;
      if (
        containsTimePollCall(node.test) ||
        (isInfiniteTest && (isEmptyLoopBody(node.body) || containsTimePollCall(node.body)))
      ) {
        const loc = offsetToLocation(lineStarts, node.start);
        violations.push({
          ruleId: "render-sync-busy-loop",
          file: relPath,
          line: loc.line,
          column: loc.column,
          message: "Synchronous busy-wait loop blocks the renderer main thread",
          hint: "Replace busy-wait polling with requestAnimationFrame, timers with cleanup, or event callbacks.",
        });
      }
    } else if (node.type === "ForStatement") {
      const isInfiniteFor = !node.test;
      if (
        containsTimePollCall(node.test) ||
        (isInfiniteFor && (isEmptyLoopBody(node.body) || containsTimePollCall(node.body)))
      ) {
        const loc = offsetToLocation(lineStarts, node.start);
        violations.push({
          ruleId: "render-sync-busy-loop",
          file: relPath,
          line: loc.line,
          column: loc.column,
          message: "Synchronous busy-wait for-loop blocks the renderer main thread",
          hint: "Avoid unbounded synchronous spin loops on the UI thread.",
        });
      }
    }
  });
}

function analyzeRenderPathAndGlobalListeners(program, bindings, relPath, lineStarts, violations) {
  let moduleHasGlobalRemove = false;
  walkAst(program, (n) => {
    if (n.type === "CallExpression" && n.callee.type === "MemberExpression") {
      const chain = getMemberChain(n.callee);
      if (
        chain === "window.removeEventListener" ||
        chain === "document.removeEventListener" ||
        chain === "globalThis.removeEventListener"
      ) {
        moduleHasGlobalRemove = true;
        return false;
      }
    }
    return true;
  });

  for (const stmt of program.body ?? []) {
    walkAst(
      stmt,
      (node) => {
        if (node.type === "CallExpression" && node.callee.type === "MemberExpression") {
          const objChain = getMemberChain(node.callee.object);
          const method = getCalleeMethodName(node.callee);
          if (method === "addEventListener" && objChain && GLOBAL_LISTENER_TARGETS.has(objChain)) {
            const optsArg = node.arguments?.[2];
            if (
              !hasObjectBooleanProp(optsArg, "once") &&
              !hasObjectProp(optsArg, "signal") &&
              !moduleHasGlobalRemove
            ) {
              const loc = offsetToLocation(lineStarts, node.start);
              violations.push({
                ruleId: "unguarded-global-listener",
                file: relPath,
                line: loc.line,
                column: loc.column,
                message: `Top-level ${objChain}.addEventListener registered without { once: true }, AbortSignal, or removeEventListener`,
                hint: "Move listener registration into a lifecycle hook with cleanup or pass { once: true } / { signal }.",
              });
            }
          }
        }
        return true;
      },
      { stopAtFunctions: true },
    );
  }

  const checkComponentRender = (fnNode, assignedName) => {
    if (!isComponentOrHookFunction(fnNode, assignedName)) return;
    if (/^use[A-Z]/.test(fnNode.id?.name ?? assignedName ?? "")) return;
    walkAst(
      fnNode.body,
      (node) => {
        if (node.type === "CallExpression") {
          const hookKind = resolveReactHookKind(node.callee, bindings);
          if (
            hookKind === "useEffect" ||
            hookKind === "useLayoutEffect" ||
            hookKind === "useMemo" ||
            hookKind === "useCallback"
          ) {
            return false;
          }
          const chain = getMemberChain(node.callee);
          if (chain === "JSON.parse" || chain === "JSON.stringify") {
            const loc = offsetToLocation(lineStarts, node.start);
            violations.push({
              ruleId: "render-heavy-json",
              file: relPath,
              line: loc.line,
              column: loc.column,
              message: `${chain} invoked synchronously in React render path`,
              hint: "Memoize serialization/parsing with useMemo or move it into an event handler / selector.",
            });
          }
          if (node.callee.type === "MemberExpression") {
            const objChain = getMemberChain(node.callee.object);
            const method = getCalleeMethodName(node.callee);
            if (
              method === "addEventListener" &&
              objChain &&
              GLOBAL_LISTENER_TARGETS.has(objChain)
            ) {
              const loc = offsetToLocation(lineStarts, node.start);
              violations.push({
                ruleId: "unguarded-global-listener",
                file: relPath,
                line: loc.line,
                column: loc.column,
                message: `${objChain}.addEventListener invoked directly in React render path`,
                hint: "Register global listeners inside useEffect with a matching removeEventListener cleanup.",
              });
            }
          }
        }
        return true;
      },
      { stopAtFunctions: true },
    );
  };

  walkAst(program, (node) => {
    if (node.type === "FunctionDeclaration") {
      checkComponentRender(node, node.id?.name);
    } else if (node.type === "VariableDeclarator" && node.id?.type === "Identifier") {
      const compFn = unwrapComponentFunction(node.init);
      if (compFn) {
        checkComponentRender(compFn, node.id.name);
      }
    }
  });
}

export function analyzeRendererSource(source, relPath, options = {}) {
  if (typeof source !== "string") {
    throw new Error("analyzeRendererSource: source must be a string");
  }
  const maxInlineDataUriBytes = options.maxInlineDataUriBytes ?? DEFAULT_MAX_INLINE_DATA_URI_BYTES;
  if (!Number.isInteger(maxInlineDataUriBytes) || maxInlineDataUriBytes < 1) {
    throw new Error("analyzeRendererSource: maxInlineDataUriBytes must be a positive integer");
  }
  const normalizedRel = toPosix(relPath);
  const program = parseSourceAst(source, normalizedRel);
  const lineStarts = buildLineStarts(source);
  const bindings = collectReactImportBindings(program);
  const violations = [];
  const forbidRawUseEffect = matchesAnyForbidGlob(normalizedRel, options.forbidRawUseEffectGlobs);

  walkAst(program, (node) => {
    if (node.type !== "CallExpression") return;
    const hookKind = resolveReactHookKind(node.callee, bindings);
    if (hookKind === "useEffect" || hookKind === "useLayoutEffect") {
      analyzeEffectCall(node, normalizedRel, lineStarts, violations);
      if (hookKind === "useEffect" && forbidRawUseEffect) {
        const loc = offsetToLocation(lineStarts, node.start);
        violations.push({
          ruleId: "forbid-raw-use-effect",
          file: normalizedRel,
          line: loc.line,
          column: loc.column,
          message: "Raw useEffect call is forbidden in files matching --forbid-raw-use-effect",
          hint: "Encapsulate external subscriptions in a dedicated custom hook or useSyncExternalStore.",
        });
      }
    }
  });

  analyzeObjectUrlLeaks(program, normalizedRel, lineStarts, violations);
  analyzeDataUriStorage(
    program,
    bindings,
    normalizedRel,
    lineStarts,
    maxInlineDataUriBytes,
    violations,
  );
  analyzeBusyLoops(program, normalizedRel, lineStarts, violations);
  analyzeRenderPathAndGlobalListeners(program, bindings, normalizedRel, lineStarts, violations);

  violations.sort(
    (a, b) =>
      cmp(a.file, b.file) ||
      a.line - b.line ||
      a.column - b.column ||
      cmp(a.ruleId, b.ruleId) ||
      cmp(a.message, b.message),
  );
  return violations;
}

function collectWebSourceFiles(appRoot) {
  const webSrcRoot = join(appRoot, "apps", "web", "src");
  if (!existsSync(webSrcRoot)) return [];
  const files = [];
  const stack = [webSrcRoot];
  while (stack.length > 0) {
    const dir = stack.pop();
    const entries = readdirSync(dir, { withFileTypes: true }).sort((a, b) => cmp(a.name, b.name));
    for (const entry of entries) {
      if (entry.isSymbolicLink()) continue;
      const full = join(dir, entry.name);
      if (entry.isDirectory()) {
        if (SKIP_DIRS.has(entry.name)) continue;
        stack.push(full);
      } else if (entry.isFile()) {
        const ext = extname(entry.name).toLowerCase();
        if (!CHECKED_EXTENSIONS.has(ext) || TEST_FILE_RE.test(entry.name)) continue;
        files.push(toPosix(relative(appRoot, full)));
      }
    }
  }
  files.sort(cmp);
  return files;
}

function collectDiffChangedWebFiles(appRoot, diffBase) {
  if (
    typeof diffBase !== "string" ||
    diffBase.trim().length === 0 ||
    diffBase.startsWith("-") ||
    hasControlChars(diffBase)
  ) {
    throw new Error(`Invalid --diff base reference: ${String(diffBase)}`);
  }
  const gitTopLevel = execFileSync("git", ["-C", appRoot, "rev-parse", "--show-toplevel"], {
    encoding: "utf8",
  }).trim();
  const diffOut = execFileSync(
    "git",
    ["-C", gitTopLevel, "diff", "--name-only", "--diff-filter=ACMR", diffBase, "--"],
    { encoding: "utf8" },
  );
  const resolvedAppRoot = resolve(appRoot);
  const changed = new Set();
  for (const rawLine of diffOut.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (!trimmed) continue;
    const absPath = resolve(gitTopLevel, trimmed);
    const relToApp = toPosix(relative(resolvedAppRoot, absPath));
    if (!relToApp.startsWith("apps/web/src/")) continue;
    const ext = extname(relToApp).toLowerCase();
    if (!CHECKED_EXTENSIONS.has(ext) || TEST_FILE_RE.test(relToApp)) continue;
    if (existsSync(absPath) && statSync(absPath).isFile()) {
      changed.add(relToApp);
    }
  }
  return [...changed].sort(cmp);
}

export function scanRendererMemory(appRoot, options = {}) {
  const resolvedRoot = resolve(appRoot);
  const files = options.diffBase
    ? collectDiffChangedWebFiles(resolvedRoot, options.diffBase)
    : collectWebSourceFiles(resolvedRoot);
  const violations = [];
  for (const relPath of files) {
    const absPath = join(resolvedRoot, relPath);
    const stat = statSync(absPath);
    if (stat.size > MAX_SCAN_FILE_BYTES) {
      throw new Error(`File exceeds maximum scan size (${MAX_SCAN_FILE_BYTES} bytes): ${relPath}`);
    }
    const source = readFileSync(absPath, "utf8");
    const fileViolations = analyzeRendererSource(source, relPath, options);
    for (const v of fileViolations) violations.push(v);
  }
  violations.sort(
    (a, b) =>
      cmp(a.file, b.file) ||
      a.line - b.line ||
      a.column - b.column ||
      cmp(a.ruleId, b.ruleId) ||
      cmp(a.message, b.message),
  );
  const counts = new Map();
  for (const v of violations) {
    counts.set(v.ruleId, (counts.get(v.ruleId) ?? 0) + 1);
  }
  const summaryByRule = Object.fromEntries([...counts.entries()].sort((a, b) => cmp(a[0], b[0])));
  return {
    schema: "afdesk-renderer-memory-lint/1",
    scannedFiles: files.length,
    violationCount: violations.length,
    summaryByRule,
    violations,
  };
}

function parseCliArgs(argv) {
  const defaultRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));
  const opts = {
    root: defaultRoot,
    diffBase: undefined,
    forbidRawUseEffectGlobs: [],
    maxInlineDataUriBytes: DEFAULT_MAX_INLINE_DATA_URI_BYTES,
    json: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--json") {
      opts.json = true;
    } else if (arg === "--root") {
      const val = argv[i + 1];
      if (!val || val.startsWith("-")) throw new Error("--root requires a directory path");
      opts.root = resolve(val);
      i += 1;
    } else if (arg === "--diff") {
      const val = argv[i + 1];
      if (!val || val.startsWith("-")) throw new Error("--diff requires a git ref");
      opts.diffBase = val;
      i += 1;
    } else if (arg === "--forbid-raw-use-effect") {
      const val = argv[i + 1];
      if (!val || val.startsWith("-")) throw new Error("--forbid-raw-use-effect requires a glob");
      opts.forbidRawUseEffectGlobs.push(val);
      i += 1;
    } else if (arg === "--max-data-uri-bytes") {
      const val = argv[i + 1];
      const parsed = Number(val);
      if (!val || !Number.isInteger(parsed) || parsed < 1) {
        throw new Error("--max-data-uri-bytes requires a positive integer");
      }
      opts.maxInlineDataUriBytes = parsed;
      i += 1;
    } else {
      throw new Error(`Unknown CLI argument: ${arg}`);
    }
  }
  return opts;
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isMain) {
  try {
    const opts = parseCliArgs(process.argv.slice(2));
    const report = scanRendererMemory(opts.root, opts);
    if (opts.json) {
      process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
    } else if (report.violationCount === 0) {
      process.stdout.write(
        `lint-renderer-memory: OK (${report.scannedFiles} file(s), 0 violations)\n`,
      );
    } else {
      for (const v of report.violations) {
        process.stderr.write(`${v.file}:${v.line}:${v.column} [${v.ruleId}] ${v.message}\n`);
      }
      process.stderr.write(
        `lint-renderer-memory: ${report.violationCount} violation(s) across ${report.scannedFiles} file(s)\n`,
      );
    }
    process.exit(report.violationCount === 0 ? 0 : 1);
  } catch (err) {
    process.stderr.write(
      `lint-renderer-memory error: ${err instanceof Error ? err.message : String(err)}\n`,
    );
    process.exit(2);
  }
}
