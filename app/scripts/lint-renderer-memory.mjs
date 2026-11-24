import { execFileSync } from "node:child_process";
import { existsSync, lstatSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const DEFAULT_MAX_INLINE_DATA_URI_CHARS = 4_096;
export const DEFAULT_MAX_INLINE_DATA_URI_BYTES = DEFAULT_MAX_INLINE_DATA_URI_CHARS;
export const MAX_SCAN_FILE_BYTES = 8 * 1024 * 1024;
const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);
const SKIP_DIRS = new Set(["node_modules", "dist", ".git", "__tests__"]);
const TEST_FILE_RE = /(?:\.test|\.spec)\.[A-Za-z0-9]+$|\.d\.mts$|\.d\.cts$|\.d\.ts$/;
const DATA_MEDIA_BASE64_RE =
  /data:(?:image|video)\/[A-Za-z0-9.+-]+(?:;[A-Za-z0-9=._+-]+)*;base64,/i;
const GLOBAL_LISTENER_TARGETS = new Set([
  "window",
  "document",
  "document.body",
  "document.documentElement",
  "globalThis",
  "self",
]);
const OBSERVER_CONSTRUCTORS = new Set([
  "ResizeObserver",
  "MutationObserver",
  "IntersectionObserver",
]);
const TIME_POLL_CALLS = new Set(["Date.now", "performance.now"]);
const DISPOSER_NAME_RE =
  /^(?:dispose|destroy|cleanup|cleanUp|teardown|tearDown|unsubscribe|unsub|stop|close|disconnect|abort|cancel|clear|remove|off)/;
const CUSTOM_DISPOSER_HELPER_RE =
  /^(?:dispose|destroy|cleanup|cleanUp|teardown|tearDown|unsubscribe|unsub|stop)(?:[A-Z_][A-Za-z0-9_]*)?$/;
const DISPOSER_FACTORY_RE =
  /^(?:dispose|destroy|cleanup|cleanUp|teardown|tearDown|unsubscribe|unsub|stop|subscribe|observe|listen|watch|connect|bind|on[A-Z])/;
const AST_SKIP_KEYS = new Set(["start", "end", "loc", "type", "raw"]);
const TS_TYPE_ONLY_NODES = new Set([
  "TSTypeAnnotation",
  "TSTypeParameterDeclaration",
  "TSTypeParameterInstantiation",
  "TSInterfaceDeclaration",
  "TSTypeAliasDeclaration",
  "TSDeclareFunction",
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

function parseSourceAst(source, relPosix) {
  const ext = extname(relPosix).toLowerCase();
  const filename =
    ext === ".tsx" || ext === ".jsx" || ext === ".ts" || ext === ".js"
      ? relPosix
      : ext === ".mts" || ext === ".cts"
        ? `${relPosix}.ts`
        : `${relPosix}.js`;
  const result = getAstParseSync()(filename, source);
  if (Array.isArray(result.errors) && result.errors.length > 0) {
    const first = result.errors[0];
    throw new Error(
      `${relPosix}: ${typeof first?.message === "string" ? first.message : "AST parse error"}`,
    );
  }
  return result.program;
}

function cmp(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function toPosix(p) {
  return p.replace(/\\/g, "/");
}

function safeRealpath(p) {
  try {
    return realpathSync.native(resolve(p));
  } catch {
    return null;
  }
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
    if (source.charCodeAt(i) === 10) starts.push(i + 1);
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
  return { line: lo + 1, column: safeOffset - (lineStarts[lo] ?? 0) + 1 };
}

function matchSegment(pattern, value) {
  let pi = 0;
  let vi = 0;
  let starPi = -1;
  let starVi = 0;
  while (vi < value.length) {
    if (pi < pattern.length && (pattern[pi] === "?" || pattern[pi] === value[vi])) {
      pi += 1;
      vi += 1;
    } else if (pi < pattern.length && pattern[pi] === "*") {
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
  while (pi < pattern.length && pattern[pi] === "*") pi += 1;
  return pi === pattern.length;
}

export function matchGlob(rawPattern, rawTarget) {
  if (typeof rawPattern !== "string" || typeof rawTarget !== "string") return false;
  const pattern = toPosix(rawPattern.trim()).replace(/^\.\//, "");
  const target = toPosix(rawTarget.trim()).replace(/^\.\//, "");
  if (pattern.length === 0 || target.length === 0) return false;
  const pSegs = pattern.split("/").filter(Boolean);
  const tSegs = target.split("/").filter(Boolean);
  const pLen = pSegs.length;
  const tLen = tSegs.length;
  const memo = new Int8Array((pLen + 1) * (tLen + 1));

  function dp(pi, ti) {
    const idx = pi * (tLen + 1) + ti;
    if (memo[idx] !== 0) return memo[idx] === 1;
    let res = false;
    if (pi === pLen) res = ti === tLen;
    else if (pSegs[pi] === "**") res = dp(pi + 1, ti) || (ti < tLen && dp(pi, ti + 1));
    else if (ti < tLen && matchSegment(pSegs[pi], tSegs[ti])) res = dp(pi + 1, ti + 1);
    memo[idx] = res ? 1 : -1;
    return res;
  }

  return dp(0, 0);
}

function matchesAnyForbidGlob(relPath, globs) {
  if (!globs || globs.length === 0) return false;
  const webRel = relPath.startsWith("apps/web/src/")
    ? relPath.slice("apps/web/src/".length)
    : relPath;
  return globs.some((g) => matchGlob(g, relPath) || matchGlob(g, webRel));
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
  if (node.type === "TSModuleDeclaration" && node.declare === true) return;
  if (onEnter(node) === false) return;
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
    if (stmt.type !== "ImportDeclaration" || stmt.source?.value !== "react") continue;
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

function containsJsx(body) {
  let found = false;
  walkAst(body, (child) => {
    if (child.type === "JSXElement" || child.type === "JSXFragment") {
      found = true;
      return false;
    }
    return true;
  });
  return found;
}

function collectComponentsAndHooks(program) {
  const results = [];
  const seenFns = new Set();
  const register = (fnNode, assignedName, allowAnonymousJsx) => {
    if (!fnNode || seenFns.has(fnNode)) return;
    const name = fnNode.id?.name ?? assignedName ?? "";
    const isHook = /^use[A-Z]/.test(name);
    const hasJsx = containsJsx(fnNode.body);
    const isComponent = (/^[A-Z]/.test(name) && hasJsx) || (allowAnonymousJsx && hasJsx);
    if (!isHook && !isComponent) return;
    seenFns.add(fnNode);
    results.push({ fnNode, name, isHook, isComponent });
  };

  walkAst(program, (node) => {
    if (node.type === "FunctionDeclaration") {
      register(node, node.id?.name, false);
    } else if (node.type === "VariableDeclarator" && node.id?.type === "Identifier") {
      const compFn = unwrapComponentFunction(node.init);
      if (compFn) register(compFn, node.id.name, false);
    } else if (node.type === "ExportDefaultDeclaration") {
      const compFn = unwrapComponentFunction(node.declaration);
      if (compFn) register(compFn, compFn.id?.name ?? "DefaultExport", true);
    }
  });
  return results;
}

function getObjectPropExpr(argNode, propName) {
  const expr = unwrapExpr(argNode);
  if (expr?.type !== "ObjectExpression") return null;
  for (const prop of expr.properties ?? []) {
    if (prop.type !== "Property") continue;
    if (getPropertyName(prop.key) === propName) return unwrapExpr(prop.value);
  }
  return null;
}

function hasObjectBooleanTrue(argNode, propName) {
  const val = getObjectPropExpr(argNode, propName);
  return val?.type === "Literal" && val.value === true;
}

function extractAssignedVarName(node, parentMap) {
  const parent = parentMap.get(node);
  if (!parent) return null;
  if (parent.type === "VariableDeclarator" && parent.id?.type === "Identifier") {
    return parent.id.name;
  }
  if (parent.type === "AssignmentExpression" && parent.left?.type === "Identifier") {
    return parent.left.name;
  }
  return null;
}

function buildEffectContext(effectBody) {
  const localFunctions = new Map();
  const localVarInits = new Map();
  const localAbortControllers = new Set();
  const localWebSockets = new Set();
  const localSignalToController = new Map();
  const parentMap = new WeakMap();

  const indexParents = (node) => {
    if (!node || typeof node !== "object") return;
    if (TS_TYPE_ONLY_NODES.has(node.type)) return;
    for (const key of Object.keys(node)) {
      if (AST_SKIP_KEYS.has(key)) continue;
      const child = node[key];
      if (Array.isArray(child)) {
        for (const item of child) {
          if (item && typeof item === "object" && typeof item.type === "string") {
            parentMap.set(item, node);
            indexParents(item);
          }
        }
      } else if (child && typeof child === "object" && typeof child.type === "string") {
        parentMap.set(child, node);
        indexParents(child);
      }
    }
  };
  indexParents(effectBody);

  walkAst(
    effectBody,
    (node) => {
      if (node.type === "FunctionDeclaration" && node.id?.name) {
        localFunctions.set(node.id.name, node);
      } else if (node.type === "VariableDeclarator" && node.id?.type === "Identifier") {
        const init = unwrapExpr(node.init);
        if (init) {
          localVarInits.set(node.id.name, init);
          if (isFunctionNode(init)) localFunctions.set(node.id.name, init);
          if (init.type === "NewExpression") {
            const ctor = getMemberChain(init.callee)?.split(".").pop();
            if (ctor === "AbortController") localAbortControllers.add(node.id.name);
            if (ctor === "WebSocket") localWebSockets.add(node.id.name);
          }
        }
      } else if (node.type === "AssignmentExpression" && node.left?.type === "Identifier") {
        const right = unwrapExpr(node.right);
        if (right?.type === "NewExpression") {
          const ctor = getMemberChain(right.callee)?.split(".").pop();
          if (ctor === "AbortController") localAbortControllers.add(node.left.name);
          if (ctor === "WebSocket") localWebSockets.add(node.left.name);
        }
      }
      return true;
    },
    { stopAtFunctions: false },
  );

  walkAst(
    effectBody,
    (node) => {
      if (node.type !== "VariableDeclarator") return true;
      const init = unwrapExpr(node.init);
      if (node.id?.type === "ObjectPattern") {
        const owner = getMemberChain(init);
        if (owner && localAbortControllers.has(owner)) {
          for (const prop of node.id.properties ?? []) {
            if (prop.type !== "Property") continue;
            if (getPropertyName(prop.key) === "signal" && prop.value?.type === "Identifier") {
              localSignalToController.set(prop.value.name, owner);
            }
          }
        }
      } else if (node.id?.type === "Identifier") {
        const initChain = getMemberChain(init);
        if (initChain?.endsWith(".signal")) {
          const owner = initChain.slice(0, -".signal".length);
          if (localAbortControllers.has(owner)) {
            localSignalToController.set(node.id.name, owner);
          }
        }
      }
      return true;
    },
    { stopAtFunctions: false },
  );

  return {
    localFunctions,
    localVarInits,
    localAbortControllers,
    localSignalToController,
    localWebSockets,
    parentMap,
  };
}

function classifyEffectResource(node, ctx) {
  if (node.type === "CallExpression") {
    const chain = getMemberChain(node.callee);
    if (
      chain === "setInterval" ||
      chain === "window.setInterval" ||
      chain === "globalThis.setInterval"
    ) {
      return {
        resource: "setInterval",
        expectedCleanups: ["clearInterval"],
        varName: extractAssignedVarName(node, ctx.parentMap),
        hasLocalAbortSignal: false,
        node,
      };
    }
    const method = getCalleeMethodName(node.callee);
    if (method === "addEventListener" && node.callee.type === "MemberExpression") {
      const optsArg = node.arguments?.[2];
      if (hasObjectBooleanTrue(optsArg, "once")) return null;
      const signalExpr = getObjectPropExpr(optsArg, "signal");
      let externalSignal = false;
      let abortCtrlVar = null;
      if (signalExpr) {
        const sigChain = getMemberChain(signalExpr);
        const owner = sigChain?.split(".")[0] ?? "";
        if (ctx.localAbortControllers.has(owner)) {
          abortCtrlVar = owner;
        } else if (sigChain && ctx.localSignalToController.has(sigChain)) {
          abortCtrlVar = ctx.localSignalToController.get(sigChain);
        } else {
          externalSignal = true;
        }
      }
      if (externalSignal) return null;
      const targetName = getMemberChain(node.callee.object);
      const isLocalWs = Boolean(targetName && ctx.localWebSockets.has(targetName));
      const expectedCleanups = ["removeEventListener"];
      if (abortCtrlVar) expectedCleanups.push("abort");
      if (isLocalWs) expectedCleanups.push("close");
      return {
        resource: "addEventListener",
        expectedCleanups,
        varName: abortCtrlVar ?? targetName,
        hasLocalAbortSignal: abortCtrlVar !== null,
        node,
      };
    }
  }
  if (node.type === "NewExpression") {
    const ctorName = getMemberChain(node.callee)?.split(".").pop() ?? "";
    if (OBSERVER_CONSTRUCTORS.has(ctorName)) {
      return {
        resource: `new ${ctorName}`,
        expectedCleanups: ["disconnect", "unobserve"],
        varName: extractAssignedVarName(node, ctx.parentMap),
        node,
      };
    }
    if (ctorName === "WebSocket") {
      return {
        resource: "new WebSocket",
        expectedCleanups: ["close"],
        varName: extractAssignedVarName(node, ctx.parentMap),
        node,
      };
    }
  }
  return null;
}

function collectTeardownsFromBody(body, localFunctions, visitedFns, out) {
  walkAst(body, (n) => {
    if (n.type === "ForStatement" || n.type === "ForOfStatement" || n.type === "ForInStatement") {
      out.hasLoop = true;
    }
    if (n.type !== "CallExpression") return true;
    const method = getCalleeMethodName(n.callee);
    const chain = getMemberChain(n.callee);
    if (method) {
      out.callCounts.set(method, (out.callCounts.get(method) ?? 0) + 1);
      if (DISPOSER_NAME_RE.test(method) && n.callee.type === "MemberExpression") {
        const recv = getMemberChain(n.callee.object);
        if (recv) out.tornDownVars.add(recv);
      }
      if (method === "clearInterval" || method === "removeEventListener") {
        for (const arg of n.arguments ?? []) {
          const argId = getMemberChain(arg);
          if (argId) out.tornDownVars.add(argId);
        }
        if (method === "removeEventListener" && n.callee.type === "MemberExpression") {
          const recv = getMemberChain(n.callee.object);
          if (recv) out.tornDownVars.add(recv);
        }
      }
      if (method === "forEach" && n.callee.type === "MemberExpression") {
        out.hasLoop = true;
      }
    }
    if (chain) out.callCounts.set(chain, (out.callCounts.get(chain) ?? 0) + 1);
    const calleeExpr = unwrapExpr(n.callee);
    if (calleeExpr?.type === "Identifier") {
      const targetFn = localFunctions.get(calleeExpr.name);
      if (targetFn && !visitedFns.has(targetFn)) {
        visitedFns.add(targetFn);
        collectTeardownsFromBody(targetFn.body, localFunctions, visitedFns, out);
      } else if (CUSTOM_DISPOSER_HELPER_RE.test(calleeExpr.name)) {
        out.hasNamedDisposer = true;
      }
    }
    return true;
  });
}

function analyzeCleanupExpr(expr, ctx) {
  const unwrapped = unwrapExpr(expr);
  if (!unwrapped) return { kind: "none" };
  if (
    unwrapped.type === "Literal" ||
    unwrapped.type === "ObjectExpression" ||
    unwrapped.type === "ArrayExpression" ||
    unwrapped.type === "NewExpression" ||
    unwrapped.type === "TemplateLiteral"
  ) {
    return { kind: "none" };
  }
  if (unwrapped.type === "Identifier") {
    if (unwrapped.name === "undefined") return { kind: "none" };
    const fnDecl = ctx.localFunctions.get(unwrapped.name);
    if (fnDecl) return analyzeCleanupExpr(fnDecl, ctx);
    const init = ctx.localVarInits.get(unwrapped.name);
    if (init) {
      if (
        init.type === "Literal" ||
        init.type === "ObjectExpression" ||
        init.type === "ArrayExpression"
      ) {
        return { kind: "none" };
      }
      if (init.type === "CallExpression") {
        const initCallee = getCalleeMethodName(init.callee) ?? "";
        if (DISPOSER_FACTORY_RE.test(initCallee)) return { kind: "delegated_disposer" };
        return { kind: "none" };
      }
    }
    if (CUSTOM_DISPOSER_HELPER_RE.test(unwrapped.name)) return { kind: "delegated_disposer" };
    return { kind: "none" };
  }
  if (unwrapped.type === "CallExpression") {
    const calleeName = getCalleeMethodName(unwrapped.callee) ?? "";
    if (DISPOSER_FACTORY_RE.test(calleeName)) {
      return { kind: "delegated_disposer" };
    }
    return { kind: "none" };
  }
  if (unwrapped.type === "ConditionalExpression") {
    const a = analyzeCleanupExpr(unwrapped.consequent, ctx);
    const b = analyzeCleanupExpr(unwrapped.alternate, ctx);
    if (a.kind === "none" && b.kind === "none") return { kind: "none" };
    if (a.kind === "delegated_disposer" || b.kind === "delegated_disposer") {
      return { kind: "delegated_disposer" };
    }
    return a.kind === "inline" ? a : b;
  }
  if (unwrapped.type === "LogicalExpression") {
    return analyzeCleanupExpr(unwrapped.right, ctx);
  }
  if (!isFunctionNode(unwrapped)) return { kind: "none" };
  if (unwrapped.body?.type === "BlockStatement" && unwrapped.body.body.length === 0) {
    return { kind: "none" };
  }
  const out = {
    callCounts: new Map(),
    tornDownVars: new Set(),
    hasLoop: false,
    hasNamedDisposer: false,
  };
  collectTeardownsFromBody(unwrapped.body, ctx.localFunctions, new Set([unwrapped]), out);
  return { kind: "inline", ...out };
}

function collectEffectRegistrations(cbBody, ctx) {
  const registrations = [];
  const returns = [];
  const skipCallbacks = new Set();

  const visit = (node, inReturnStmt) => {
    if (!node || typeof node !== "object") return;
    if (TS_TYPE_ONLY_NODES.has(node.type)) return;
    if (node.type === "ReturnStatement" && !inReturnStmt) {
      returns.push({
        start: node.start ?? 0,
        cleanup: analyzeCleanupExpr(node.argument, ctx),
      });
      return;
    }
    const reg = classifyEffectResource(node, ctx);
    if (reg) {
      registrations.push(reg);
      if (node.type === "CallExpression") {
        if (reg.resource === "setInterval" && node.arguments?.[0]) {
          skipCallbacks.add(unwrapExpr(node.arguments[0]));
        }
        if (reg.resource === "addEventListener" && node.arguments?.[1]) {
          skipCallbacks.add(unwrapExpr(node.arguments[1]));
        }
      } else if (node.type === "NewExpression" && node.arguments?.[0]) {
        skipCallbacks.add(unwrapExpr(node.arguments[0]));
      }
    }
    if (node.type === "CallExpression") {
      const iifeFn = unwrapExpr(node.callee);
      if (isFunctionNode(iifeFn) && !skipCallbacks.has(iifeFn)) {
        visit(iifeFn.body, true);
      }
    }
    for (const key of Object.keys(node)) {
      if (AST_SKIP_KEYS.has(key)) continue;
      const child = node[key];
      const visitChild = (item) => {
        if (!item || typeof item !== "object" || typeof item.type !== "string") return;
        if (skipCallbacks.has(item)) return;
        if (isFunctionNode(item)) {
          const isPromiseCallback =
            node.type === "CallExpression" &&
            (getCalleeMethodName(node.callee) === "then" ||
              getCalleeMethodName(node.callee) === "catch" ||
              getCalleeMethodName(node.callee) === "finally");
          if (isPromiseCallback) {
            visit(item.body, true);
          }
          return;
        }
        visit(item, inReturnStmt);
      };
      if (Array.isArray(child)) {
        for (const item of child) visitChild(item);
      } else {
        visitChild(child);
      }
    }
  };
  visit(cbBody, false);
  return { registrations, returns };
}

function analyzeEffectCall(callNode, relPath, lineStarts, violations) {
  const cb = unwrapExpr(callNode.arguments?.[0]);
  if (!cb || !isFunctionNode(cb)) return;
  const ctx = buildEffectContext(cb.body);
  const { registrations, returns } = collectEffectRegistrations(cb.body, ctx);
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
        hint: "Use a synchronous effect callback and return a cleanup function that tears down the resource.",
      });
    }
    return;
  }

  const activeCleanups = returns.filter((r) => r.cleanup.kind !== "none").map((r) => r.cleanup);
  const resourceTotals = new Map();
  for (const reg of registrations) {
    resourceTotals.set(reg.resource, (resourceTotals.get(reg.resource) ?? 0) + 1);
  }

  for (const reg of registrations) {
    const loc = offsetToLocation(lineStarts, reg.node.start);
    const earlyBareReturn = returns.some(
      (r) => r.cleanup.kind === "none" && r.start > (reg.node.end ?? 0),
    );
    if (earlyBareReturn) {
      violations.push({
        ruleId: "uncleaned-effect-resource",
        file: relPath,
        line: loc.line,
        column: loc.column,
        message: `${reg.resource} precedes an early return without cleanup`,
        hint: `Clean up ${reg.resource} before returning early or move the guard before registration.`,
      });
      continue;
    }
    if (activeCleanups.length === 0) {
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
      if (cleanup.kind === "delegated_disposer") return true;
      if (cleanup.hasNamedDisposer) return true;
      const matchingCount = reg.expectedCleanups.reduce(
        (sum, expected) => sum + (cleanup.callCounts.get(expected) ?? 0),
        0,
      );
      if (matchingCount === 0) return false;
      if (reg.varName && !cleanup.hasLoop) {
        if (cleanup.tornDownVars.has(reg.varName)) {
          return true;
        }
        return false;
      }
      const totalOfKind = resourceTotals.get(reg.resource) ?? 1;
      if (totalOfKind > 1 && !cleanup.hasLoop) {
        if (reg.hasLocalAbortSignal && (cleanup.callCounts.get("abort") ?? 0) > 0) {
          return true;
        }
        return matchingCount >= totalOfKind;
      }
      return true;
    });
    if (!satisfied) {
      violations.push({
        ruleId: "uncleaned-effect-resource",
        file: relPath,
        line: loc.line,
        column: loc.column,
        message: `${reg.resource} inside effect is not torn down by the returned cleanup function`,
        hint: `Invoke ${reg.expectedCleanups.join(" or ")} for every registered ${reg.resource} in cleanup.`,
      });
    }
  }
}

function collectObjectUrlAliases(scopeNode) {
  const createAliases = new Set();
  const revokeAliases = new Set();
  walkAst(scopeNode, (node) => {
    if (node.type !== "VariableDeclarator") return;
    const init = unwrapExpr(node.init);
    const initChain = getMemberChain(init);
    if (node.id?.type === "ObjectPattern") {
      if (initChain !== "URL" && initChain !== "window.URL" && initChain !== "globalThis.URL")
        return;
      for (const prop of node.id.properties ?? []) {
        if (prop.type !== "Property") continue;
        const key = getPropertyName(prop.key);
        const localName = prop.value?.type === "Identifier" ? prop.value.name : null;
        if (key === "createObjectURL" && localName) createAliases.add(localName);
        if (key === "revokeObjectURL" && localName) revokeAliases.add(localName);
      }
    } else if (node.id?.type === "Identifier") {
      const targetChain =
        init?.type === "CallExpression" && getCalleeMethodName(init.callee) === "bind"
          ? getMemberChain(init.callee.object)
          : initChain;
      if (
        targetChain === "URL.createObjectURL" ||
        targetChain === "window.URL.createObjectURL" ||
        targetChain === "globalThis.URL.createObjectURL"
      ) {
        createAliases.add(node.id.name);
      }
      if (
        targetChain === "URL.revokeObjectURL" ||
        targetChain === "window.URL.revokeObjectURL" ||
        targetChain === "globalThis.URL.revokeObjectURL"
      ) {
        revokeAliases.add(node.id.name);
      }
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

function analyzeObjectUrlLeaks(program, components, relPath, lineStarts, violations) {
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
  for (const comp of components) {
    const localAliases = collectObjectUrlAliases(comp.fnNode);
    const createNames = new Set([...moduleAliases.createAliases, ...localAliases.createAliases]);
    const revokeNames = new Set([...moduleAliases.revokeAliases, ...localAliases.revokeAliases]);
    const creates = [];
    let hasLocalRevoke = false;
    walkAst(comp.fnNode.body, (n) => {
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
          hint: "Revoke created object URLs in an effect cleanup or use a tracked URL registry.",
        });
      }
    }
  }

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

function foldStaticString(node) {
  const expr = unwrapExpr(node);
  if (!expr) return null;
  if (expr.type === "Literal" && typeof expr.value === "string") return expr.value;
  if (expr.type === "TemplateLiteral" && (expr.expressions?.length ?? 0) === 0) {
    return (expr.quasis ?? []).map((q) => q.value?.cooked ?? q.value?.raw ?? "").join("");
  }
  if (expr.type === "BinaryExpression" && expr.operator === "+") {
    const left = foldStaticString(expr.left);
    const right = foldStaticString(expr.right);
    if (left !== null && right !== null) return `${left}${right}`;
  }
  return null;
}

function isDynamicMediaBase64Expr(node, taintedVars, fileReaderVars) {
  const expr = unwrapExpr(node);
  if (!expr) return false;
  if (expr.type === "Identifier") return taintedVars.has(expr.name);
  if (expr.type === "MemberExpression") {
    const obj = unwrapExpr(expr.object);
    if (
      obj?.type === "Identifier" &&
      fileReaderVars.has(obj.name) &&
      getPropertyName(expr.property) === "result"
    ) {
      return true;
    }
  }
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
      } else if (isDynamicMediaBase64Expr(cur, taintedVars, fileReaderVars)) {
        return true;
      }
    }
    const joined = parts.join("");
    return /data:(?:image|video)\//i.test(joined) && /base64,/i.test(joined);
  }
  if (expr.type === "CallExpression") {
    if (getCalleeMethodName(expr.callee) === "toDataURL") return true;
    const calleeName = getMemberChain(expr.callee);
    if (
      calleeName === "String" &&
      expr.arguments?.[0] &&
      isDynamicMediaBase64Expr(expr.arguments[0], taintedVars, fileReaderVars)
    ) {
      return true;
    }
  }
  if (isFunctionNode(expr)) {
    if (expr.body?.type !== "BlockStatement") {
      return isDynamicMediaBase64Expr(expr.body, taintedVars, fileReaderVars);
    }
    let returnsDynamic = false;
    walkAst(
      expr.body,
      (n) => {
        if (
          n.type === "ReturnStatement" &&
          isDynamicMediaBase64Expr(n.argument, taintedVars, fileReaderVars)
        ) {
          returnsDynamic = true;
          return false;
        }
        return true;
      },
      { stopAtFunctions: true },
    );
    return returnsDynamic;
  }
  return false;
}

function analyzeDataUriStorage(program, bindings, relPath, lineStarts, maxChars, violations) {
  const stateSetters = new Set();
  const fileReaderVars = new Set();
  const taintedVars = new Set();

  walkAst(program, (node) => {
    if (node.type === "VariableDeclarator") {
      const init = unwrapExpr(node.init);
      if (
        init?.type === "CallExpression" &&
        resolveReactHookKind(init.callee, bindings) === "useState"
      ) {
        const second = node.id?.type === "ArrayPattern" ? node.id.elements?.[1] : null;
        if (second?.type === "Identifier") stateSetters.add(second.name);
      }
    }
    if (node.type === "CallExpression" && getCalleeMethodName(node.callee) === "readAsDataURL") {
      const owner = getMemberChain(node.callee.object);
      if (owner) fileReaderVars.add(owner);
    }
  });

  walkAst(program, (node) => {
    if (node.type === "VariableDeclarator" && node.id?.type === "Identifier") {
      if (isDynamicMediaBase64Expr(node.init, taintedVars, fileReaderVars)) {
        taintedVars.add(node.id.name);
      }
    }
  });

  const flaggedNodes = new Set();
  walkAst(program, (node) => {
    if (
      node.type === "Literal" ||
      node.type === "TemplateLiteral" ||
      (node.type === "BinaryExpression" && node.operator === "+")
    ) {
      const folded = foldStaticString(node);
      if (folded !== null) {
        const m = DATA_MEDIA_BASE64_RE.exec(folded);
        if (m) {
          const payloadLen = folded.length - (m.index + m[0].length);
          if (payloadLen > maxChars && !flaggedNodes.has(node)) {
            flaggedNodes.add(node);
            const loc = offsetToLocation(lineStarts, node.start);
            violations.push({
              ruleId: "large-inline-data-uri",
              file: relPath,
              line: loc.line,
              column: loc.column,
              message: `Inline media base64 data URI payload (${payloadLen} chars) exceeds ${maxChars}-char limit`,
              hint: "Serve large images/videos via managed object URLs or static assets instead of inline base64.",
            });
            return false;
          }
        }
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
          if (
            isDynamicMediaBase64Expr(arg, taintedVars, fileReaderVars) &&
            !flaggedNodes.has(arg)
          ) {
            flaggedNodes.add(arg);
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
    return true;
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

function isAlwaysTruthyLiteral(node) {
  const expr = unwrapExpr(node);
  return (
    expr?.type === "Literal" &&
    (expr.value === true || (typeof expr.value === "number" && expr.value !== 0))
  );
}

function isPureTimePollCondition(node) {
  const expr = unwrapExpr(node);
  if (!expr) return false;
  if (expr.type === "LogicalExpression" && expr.operator === "&&") return false;
  return containsTimePollCall(expr);
}

function isEmptyLoopBody(body) {
  if (!body || body.type === "EmptyStatement") return true;
  return body.type === "BlockStatement" && body.body.length === 0;
}

function analyzeBusyLoops(program, relPath, lineStarts, violations) {
  walkAst(program, (node) => {
    if (node.type === "WhileStatement" || node.type === "DoWhileStatement") {
      const empty = isEmptyLoopBody(node.body);
      const infinite = isAlwaysTruthyLiteral(node.test);
      if (
        (containsTimePollCall(node.test) && (empty || isPureTimePollCondition(node.test))) ||
        (infinite && (empty || containsTimePollCall(node.body)))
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
      const empty = isEmptyLoopBody(node.body);
      const infinite = !node.test || isAlwaysTruthyLiteral(node.test);
      if (
        (node.test &&
          containsTimePollCall(node.test) &&
          (empty || isPureTimePollCondition(node.test))) ||
        (infinite && (empty || containsTimePollCall(node.body)))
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

function analyzeRenderPathAndGlobalListeners(
  program,
  bindings,
  components,
  relPath,
  lineStarts,
  violations,
) {
  const removedTargets = new Set();
  walkAst(program, (n) => {
    if (n.type === "CallExpression" && n.callee.type === "MemberExpression") {
      const objChain = getMemberChain(n.callee.object);
      if (getCalleeMethodName(n.callee) === "removeEventListener" && objChain) {
        removedTargets.add(objChain);
      }
    }
  });

  for (const stmt of program.body ?? []) {
    if (
      stmt.type === "FunctionDeclaration" ||
      stmt.type === "ClassDeclaration" ||
      (stmt.type === "ExportNamedDeclaration" &&
        (stmt.declaration?.type === "FunctionDeclaration" ||
          stmt.declaration?.type === "ClassDeclaration")) ||
      (stmt.type === "ExportDefaultDeclaration" &&
        (isFunctionNode(unwrapExpr(stmt.declaration)) ||
          stmt.declaration?.type === "ClassDeclaration"))
    ) {
      continue;
    }
    walkAst(
      stmt,
      (node) => {
        if (node.type === "CallExpression" && node.callee.type === "MemberExpression") {
          const objChain = getMemberChain(node.callee.object);
          if (
            getCalleeMethodName(node.callee) === "addEventListener" &&
            objChain &&
            GLOBAL_LISTENER_TARGETS.has(objChain)
          ) {
            const optsArg = node.arguments?.[2];
            if (
              !hasObjectBooleanTrue(optsArg, "once") &&
              !getObjectPropExpr(optsArg, "signal") &&
              !removedTargets.has(objChain)
            ) {
              const loc = offsetToLocation(lineStarts, node.start);
              violations.push({
                ruleId: "unguarded-global-listener",
                file: relPath,
                line: loc.line,
                column: loc.column,
                message: `Top-level ${objChain}.addEventListener registered without { once: true }, AbortSignal, or matching removeEventListener`,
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

  for (const comp of components) {
    if (!comp.isComponent) continue;
    walkAst(
      comp.fnNode.body,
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
            if (
              getCalleeMethodName(node.callee) === "addEventListener" &&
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
  }
}

function dedupeAndSortViolations(violations) {
  const seen = new Set();
  const unique = [];
  for (const v of violations) {
    const key = `${v.file}\0${v.line}\0${v.column}\0${v.ruleId}\0${v.message}`;
    if (seen.has(key)) continue;
    seen.add(key);
    unique.push(v);
  }
  unique.sort(
    (a, b) =>
      cmp(a.file, b.file) ||
      a.line - b.line ||
      a.column - b.column ||
      cmp(a.ruleId, b.ruleId) ||
      cmp(a.message, b.message),
  );
  return unique;
}

export function analyzeRendererSource(source, relPath, options = {}) {
  if (typeof source !== "string") {
    throw new Error("analyzeRendererSource: source must be a string");
  }
  const maxChars =
    options.maxInlineDataUriChars ??
    options.maxInlineDataUriBytes ??
    DEFAULT_MAX_INLINE_DATA_URI_CHARS;
  if (!Number.isInteger(maxChars) || maxChars < 1) {
    throw new Error("analyzeRendererSource: maxInlineDataUriChars must be a positive integer");
  }
  const normalizedRel = toPosix(relPath);
  const program = parseSourceAst(source, normalizedRel);
  const lineStarts = buildLineStarts(source);
  const bindings = collectReactImportBindings(program);
  const components = collectComponentsAndHooks(program);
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

  analyzeObjectUrlLeaks(program, components, normalizedRel, lineStarts, violations);
  analyzeDataUriStorage(program, bindings, normalizedRel, lineStarts, maxChars, violations);
  analyzeBusyLoops(program, normalizedRel, lineStarts, violations);
  analyzeRenderPathAndGlobalListeners(
    program,
    bindings,
    components,
    normalizedRel,
    lineStarts,
    violations,
  );

  return dedupeAndSortViolations(violations);
}

function collectWebSourceFiles(canonicalAppRoot) {
  const webSrcRoot = join(canonicalAppRoot, "apps", "web", "src");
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
        files.push(toPosix(relative(canonicalAppRoot, full)));
      }
    }
  }
  files.sort(cmp);
  return files;
}

function collectDiffChangedWebFiles(canonicalAppRoot, diffBase) {
  if (
    typeof diffBase !== "string" ||
    diffBase.trim().length === 0 ||
    diffBase.startsWith("-") ||
    hasControlChars(diffBase)
  ) {
    throw new Error(`Invalid --diff base reference: ${String(diffBase)}`);
  }
  const gitTopLevel = realpathSync.native(
    execFileSync("git", ["-C", canonicalAppRoot, "rev-parse", "--show-toplevel"], {
      encoding: "utf8",
    }).trim(),
  );
  const diffOut = execFileSync(
    "git",
    ["-C", gitTopLevel, "diff", "-z", "--name-only", "--diff-filter=ACMR", diffBase, "--"],
    { encoding: "utf8" },
  );
  const untrackedOut = execFileSync(
    "git",
    ["-C", gitTopLevel, "ls-files", "-z", "--others", "--exclude-standard", "--"],
    { encoding: "utf8" },
  );
  const changed = new Set();
  for (const rawEntry of `${diffOut}\0${untrackedOut}`.split("\0")) {
    if (!rawEntry) continue;
    const absPath = resolve(gitTopLevel, rawEntry);
    if (!existsSync(absPath)) continue;
    const lstat = lstatSync(absPath);
    if (lstat.isSymbolicLink() || !lstat.isFile()) continue;
    const realFile = realpathSync.native(absPath);
    const relToApp = toPosix(relative(canonicalAppRoot, realFile));
    if (!relToApp.startsWith("apps/web/src/")) continue;
    const ext = extname(relToApp).toLowerCase();
    if (!CHECKED_EXTENSIONS.has(ext) || TEST_FILE_RE.test(relToApp)) continue;
    changed.add(relToApp);
  }
  return [...changed].sort(cmp);
}

export function scanRendererMemory(appRoot, options = {}) {
  const canonicalRoot = safeRealpath(appRoot);
  if (!canonicalRoot) {
    throw new Error(`scanRendererMemory: root directory does not exist: ${String(appRoot)}`);
  }
  const files =
    options.diffBase !== undefined
      ? collectDiffChangedWebFiles(canonicalRoot, options.diffBase)
      : collectWebSourceFiles(canonicalRoot);
  const violations = [];
  for (const relPath of files) {
    const absPath = join(canonicalRoot, relPath);
    const stat = lstatSync(absPath);
    if (stat.isSymbolicLink() || !stat.isFile()) continue;
    if (stat.size > MAX_SCAN_FILE_BYTES) {
      throw new Error(`File exceeds maximum scan size (${MAX_SCAN_FILE_BYTES} bytes): ${relPath}`);
    }
    const source = readFileSync(absPath, "utf8");
    for (const v of analyzeRendererSource(source, relPath, options)) {
      violations.push(v);
    }
  }
  const sortedViolations = dedupeAndSortViolations(violations);
  const counts = new Map();
  for (const v of sortedViolations) {
    counts.set(v.ruleId, (counts.get(v.ruleId) ?? 0) + 1);
  }
  const summaryByRule = Object.fromEntries([...counts.entries()].sort((a, b) => cmp(a[0], b[0])));
  return {
    schema: "afdesk-renderer-memory-lint/1",
    scannedFiles: files.length,
    violationCount: sortedViolations.length,
    summaryByRule,
    violations: sortedViolations,
  };
}

function parseCliArgs(argv) {
  const defaultRoot = resolve(fileURLToPath(new URL("..", import.meta.url)));
  const opts = {
    root: defaultRoot,
    diffBase: undefined,
    forbidRawUseEffectGlobs: [],
    maxInlineDataUriChars: DEFAULT_MAX_INLINE_DATA_URI_CHARS,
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
    } else if (arg === "--max-data-uri-bytes" || arg === "--max-data-uri-chars") {
      const val = argv[i + 1];
      if (!val || !/^\d+$/.test(val)) {
        throw new Error(`${arg} requires a base-10 positive integer`);
      }
      const parsed = Number(val);
      if (!Number.isSafeInteger(parsed) || parsed < 1) {
        throw new Error(`${arg} requires a base-10 positive integer`);
      }
      opts.maxInlineDataUriChars = parsed;
      i += 1;
    } else {
      throw new Error(`Unknown CLI argument: ${arg}`);
    }
  }
  return opts;
}

const resolvedArgv1 = process.argv[1] ? safeRealpath(process.argv[1]) : null;
const resolvedSelf = safeRealpath(fileURLToPath(import.meta.url));
const isMain = Boolean(resolvedArgv1 && resolvedSelf && resolvedArgv1 === resolvedSelf);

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
        process.stderr.write(
          `${v.file}:${v.line}:${v.column} [${v.ruleId}] ${v.message} (${v.hint})\n`,
        );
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
