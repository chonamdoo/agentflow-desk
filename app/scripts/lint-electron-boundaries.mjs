import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, realpathSync, statSync } from "node:fs";
import { builtinModules, createRequire } from "node:module";
import { extname, join, posix, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

let cachedParseSync = null;

function getAstParseSync() {
  if (cachedParseSync) return cachedParseSync;
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("lint-electron-boundaries: rolldown/experimental parseSync unavailable");
  }
  cachedParseSync = rolldownExp.parseSync;
  return cachedParseSync;
}

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);
const SKIP_DIRS = new Set(["node_modules", "dist", ".git", ".turbo", "drizzle", "fixtures"]);
const TEST_DIR_SEGMENTS = new Set(["__tests__", "test", "tests", "e2e"]);

const ALL_NODE_BUILTINS = new Set([
  ...builtinModules.map((mod) => (mod.startsWith("node:") ? mod.slice(5) : mod).split("/")[0]),
  "original-fs",
]);

const SYNC_IO_SOURCE_MODULES = new Set([
  "fs",
  "node:fs",
  "original-fs",
  "node:original-fs",
  "child_process",
  "node:child_process",
]);

const MODULE_LOADER_NAMES = new Set(["module", "node:module"]);

const BLOCKING_SYNC_IO_FNS = new Set([
  "readFileSync",
  "writeFileSync",
  "execFileSync",
  "execSync",
  "spawnSync",
]);

const FUNCTION_INVOKE_PROPS = new Set(["call", "apply", "bind"]);

export const DEFAULT_MAIN_SYNC_IO_ALLOWLIST = new Set([
  "apps/desktop/src/main/diagnostics.ts",
  "apps/desktop/src/main/first-run.ts",
  "apps/desktop/src/main/server-plan.ts",
  "apps/desktop/src/main/updates/updater.ts",
  "apps/desktop/src/main/versions.ts",
  "apps/desktop/src/main/window-state.ts",
]);

export const ELECTRON_BOUNDARY_RULES = Object.freeze({
  RENDERER_NO_ELECTRON: "renderer-no-electron-import",
  RENDERER_NO_NODE_BUILTIN: "renderer-no-node-builtin",
  RENDERER_NO_SERVER_OR_RUNNER: "renderer-no-server-or-runner-import",
  PRELOAD_NO_APP_CROSS_IMPORT: "preload-no-app-cross-import",
  PRELOAD_NO_NODE_IO: "preload-no-node-io",
  MAIN_NO_RENDERER_IMPORT: "main-no-renderer-import",
  MAIN_NO_BLOCKING_SYNC_IO: "main-no-blocking-sync-io",
  PARSE_ERROR: "electron-boundary-parse-error",
});

const REMEDIATION = Object.freeze({
  [ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON]:
    "Expose a narrow typed IPC method in apps/desktop/src/preload/preload.ts and @codeden/contracts instead of importing electron in renderer code.",
  [ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN]:
    "Keep renderer code browser-safe; move Node.js I/O or OS access behind the server HTTP/WS API or desktop IPC bridge.",
  [ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER]:
    "Import shared contracts from @codeden/contracts and talk to server/runner through HTTP/WebSocket APIs instead of direct imports.",
  [ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT]:
    "Keep preload isolated to electron, @codeden/contracts, and apps/desktop/src/shared/.",
  [ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO]:
    "Move filesystem, network, and child_process operations out of preload into validated ipcMain handlers in apps/desktop/src/main/.",
  [ELECTRON_BOUNDARY_RULES.MAIN_NO_RENDERER_IMPORT]:
    "Keep Electron main process free of React and renderer source; share message schemas via @codeden/contracts or apps/desktop/src/shared/.",
  [ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO]:
    "Replace blocking sync I/O with async fs/promises or async child_process calls in interactive IPC/window hot paths.",
  [ELECTRON_BOUNDARY_RULES.PARSE_ERROR]:
    "Fix the syntax error so static boundary analysis can inspect every import and call.",
});

const LAYER_ROOTS = ["apps/web/src", "apps/desktop/src/preload", "apps/desktop/src/main"];

function parserFilenameFor(relPosix) {
  const ext = extname(relPosix).toLowerCase();
  if (ext === ".tsx" || ext === ".jsx" || ext === ".ts" || ext === ".js") return relPosix;
  if (ext === ".mts" || ext === ".cts") return `${relPosix}.ts`;
  return `${relPosix}.js`;
}

function classifyLayer(relPosix) {
  if (relPosix.startsWith("apps/web/src/")) return "renderer";
  if (relPosix.startsWith("apps/desktop/src/preload/")) return "preload";
  if (relPosix.startsWith("apps/desktop/src/main/")) return "main";
  return null;
}

function isTestFile(relPosix) {
  if (relPosix.includes(".test.") || relPosix.includes(".spec.")) return true;
  return relPosix.split("/").some((segment) => TEST_DIR_SEGMENTS.has(segment));
}

function isCheckableSourceFile(relPosix) {
  if (classifyLayer(relPosix) === null) return false;
  if (isTestFile(relPosix)) return false;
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

function walkEstree(node, visitor, parent = null) {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) walkEstree(item, visitor, parent);
    return;
  }
  if (typeof node.type !== "string") return;
  visitor(node, parent);
  for (const [key, value] of Object.entries(node)) {
    if (key === "start" || key === "end" || key === "loc" || key === "range") continue;
    if (value && typeof value === "object") {
      walkEstree(value, visitor, node);
    }
  }
}

function collectPatternBindingNames(pattern, out) {
  if (!pattern || typeof pattern !== "object") return;
  if (pattern.type === "Identifier") {
    out.add(pattern.name);
    return;
  }
  if (pattern.type === "AssignmentPattern") {
    collectPatternBindingNames(pattern.left, out);
    return;
  }
  if (pattern.type === "RestElement") {
    collectPatternBindingNames(pattern.argument, out);
    return;
  }
  if (pattern.type === "ArrayPattern") {
    for (const elem of pattern.elements ?? []) collectPatternBindingNames(elem, out);
    return;
  }
  if (pattern.type === "ObjectPattern") {
    for (const prop of pattern.properties ?? []) {
      if (prop.type === "RestElement") collectPatternBindingNames(prop.argument, out);
      else if (prop.type === "Property") collectPatternBindingNames(prop.value, out);
    }
  }
}

function walkEstreeWithShadows(node, visitor, shadowed = new Set(), parent = null) {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) walkEstreeWithShadows(item, visitor, shadowed, parent);
    return;
  }
  if (typeof node.type !== "string") return;

  let nextShadowed = shadowed;
  if (
    node.type === "FunctionDeclaration" ||
    node.type === "FunctionExpression" ||
    node.type === "ArrowFunctionExpression"
  ) {
    const paramNames = new Set();
    for (const param of node.params ?? []) collectPatternBindingNames(param, paramNames);
    if (paramNames.size > 0) {
      nextShadowed = new Set(shadowed);
      for (const name of paramNames) nextShadowed.add(name);
    }
  } else if (node.type === "CatchClause" && node.param) {
    const catchNames = new Set();
    collectPatternBindingNames(node.param, catchNames);
    if (catchNames.size > 0) {
      nextShadowed = new Set(shadowed);
      for (const name of catchNames) nextShadowed.add(name);
    }
  }

  visitor(node, nextShadowed, parent);
  for (const [key, value] of Object.entries(node)) {
    if (key === "start" || key === "end" || key === "loc" || key === "range") continue;
    if (value && typeof value === "object") {
      walkEstreeWithShadows(value, visitor, nextShadowed, node);
    }
  }
}

function unwrapExpr(node) {
  let cur = node;
  while (cur) {
    if (
      cur.type === "ChainExpression" ||
      cur.type === "ParenthesizedExpression" ||
      cur.type === "TSAsExpression" ||
      cur.type === "TSSatisfiesExpression" ||
      cur.type === "TSNonNullExpression" ||
      cur.type === "TSTypeAssertion"
    ) {
      cur = cur.expression;
      continue;
    }
    if (cur.type === "SequenceExpression" && cur.expressions?.length > 0) {
      cur = cur.expressions[cur.expressions.length - 1];
      continue;
    }
    break;
  }
  return cur;
}

function unwrapBindingTarget(pattern) {
  let cur = pattern;
  while (cur?.type === "AssignmentPattern") {
    cur = cur.left;
  }
  return cur?.type === "Identifier" ? cur.name : null;
}

function objectPatternPropertyKey(prop) {
  if (prop?.type !== "Property") return null;
  if (!prop.computed && prop.key?.type === "Identifier") return prop.key.name;
  const lit = unwrapExpr(prop.key);
  if (lit?.type === "Literal" && typeof lit.value === "string") return lit.value;
  return null;
}

function memberPropertyName(memberNode) {
  if (memberNode?.type !== "MemberExpression") return null;
  if (!memberNode.computed && memberNode.property?.type === "Identifier") {
    return memberNode.property.name;
  }
  if (memberNode.computed) {
    const lit = unwrapExpr(memberNode.property);
    if (lit?.type === "Literal" && typeof lit.value === "string") {
      return lit.value;
    }
    if (
      lit?.type === "TemplateLiteral" &&
      lit.expressions.length === 0 &&
      lit.quasis.length === 1
    ) {
      return lit.quasis[0]?.value?.cooked ?? lit.quasis[0]?.value?.raw ?? null;
    }
  }
  return null;
}

function evalStaticStrings(rawNode, constBindings, depth = 0, visited = new Set()) {
  if (!rawNode || depth > 8) return [];
  const node = unwrapExpr(rawNode);
  if (!node) return [];
  if (node.type === "Literal" && typeof node.value === "string") {
    return [node.value];
  }
  if (node.type === "TemplateLiteral") {
    const quasis = node.quasis ?? [];
    const exprs = node.expressions ?? [];
    let acc = [quasis[0]?.value?.cooked ?? quasis[0]?.value?.raw ?? ""];
    for (let i = 0; i < exprs.length; i += 1) {
      const parts = evalStaticStrings(exprs[i], constBindings, depth + 1, visited);
      if (parts.length === 0) return [];
      const tail = quasis[i + 1]?.value?.cooked ?? quasis[i + 1]?.value?.raw ?? "";
      const next = [];
      for (const prefix of acc) {
        for (const part of parts) {
          next.push(`${prefix}${part}${tail}`);
          if (next.length >= 16) break;
        }
        if (next.length >= 16) break;
      }
      acc = next;
    }
    return acc;
  }
  if (node.type === "BinaryExpression" && node.operator === "+") {
    const lefts = evalStaticStrings(node.left, constBindings, depth + 1, visited);
    const rights = evalStaticStrings(node.right, constBindings, depth + 1, visited);
    if (lefts.length === 0 || rights.length === 0) return [];
    const combined = [];
    for (const l of lefts) {
      for (const r of rights) {
        combined.push(`${l}${r}`);
        if (combined.length >= 16) return combined;
      }
    }
    return combined;
  }
  if (node.type === "Identifier") {
    if (visited.has(node.name)) return [];
    const inits = constBindings.get(node.name);
    if (!inits || inits.length === 0) return [];
    const nextVisited = new Set(visited);
    nextVisited.add(node.name);
    const out = new Set();
    for (const init of inits) {
      for (const value of evalStaticStrings(init, constBindings, depth + 1, nextVisited)) {
        out.add(value);
        if (out.size >= 16) break;
      }
    }
    return [...out];
  }
  return [];
}

function isProcessObject(rawNode) {
  const node = unwrapExpr(rawNode);
  if (node?.type === "Identifier" && node.name === "process") return true;
  if (node?.type === "MemberExpression" && memberPropertyName(node) === "process") {
    const root = unwrapExpr(node.object);
    return root?.type === "Identifier" && root.name === "globalThis";
  }
  return false;
}

function isGetBuiltinModuleCall(callee, builtinModuleFns) {
  if (!callee) return false;
  if (callee.type === "Identifier" && builtinModuleFns.has(callee.name)) return true;
  if (callee.type === "MemberExpression" && memberPropertyName(callee) === "getBuiltinModule") {
    return isProcessObject(callee.object);
  }
  return false;
}

function isBaseRequireCallee(callee) {
  if (!callee) return false;
  if (callee.type === "Identifier" && callee.name === "require") return true;
  if (callee.type === "MemberExpression" && memberPropertyName(callee) === "require") {
    const obj = unwrapExpr(callee.object);
    return (
      obj?.type === "Identifier" &&
      (obj.name === "module" ||
        obj.name === "globalThis" ||
        obj.name === "window" ||
        obj.name === "self")
    );
  }
  return false;
}

function unwrapModuleSpecifiers(rawNode, ctx) {
  let node = unwrapExpr(rawNode);
  if (node?.type === "AwaitExpression") {
    node = unwrapExpr(node.argument);
  }
  if (!node) return [];
  if (node.type === "ImportExpression") {
    return evalStaticStrings(node.source, ctx.constBindings);
  }
  if (node.type === "CallExpression") {
    const callee = unwrapExpr(node.callee);
    if (isRequireLikeCall(callee, ctx) || isGetBuiltinModuleCall(callee, ctx.builtinModuleFns)) {
      return evalStaticStrings(node.arguments?.[0], ctx.constBindings);
    }
  }
  return [];
}

function isCreateRequireCall(rawNode, ctx) {
  const node = unwrapExpr(rawNode);
  if (node?.type !== "CallExpression") return false;
  const callee = unwrapExpr(node.callee);
  if (!callee) return false;
  if (callee.type === "Identifier" && ctx.createRequireCallables.has(callee.name)) return true;
  if (callee.type === "MemberExpression" && memberPropertyName(callee) === "createRequire") {
    const obj = unwrapExpr(callee.object);
    if (obj?.type === "Identifier" && ctx.moduleNamespaces.has(obj.name)) return true;
    const mods = unwrapModuleSpecifiers(obj, ctx);
    return mods.some((spec) => MODULE_LOADER_NAMES.has(stripSpecifierQuery(spec)));
  }
  return false;
}

function isRequireLikeCall(callee, ctx) {
  if (!callee) return false;
  if (isBaseRequireCallee(callee)) return true;
  if (callee.type === "Identifier" && ctx.customRequireFns.has(callee.name)) return true;
  if (callee.type === "CallExpression" && isCreateRequireCall(callee, ctx)) return true;
  return false;
}

function collectModuleContext(ast) {
  const constBindings = new Map();
  const createRequireCallables = new Set();
  const moduleNamespaces = new Set();
  const customRequireFns = new Set();
  const builtinModuleFns = new Set();

  walkEstree(ast.program, (node) => {
    if (node.type === "VariableDeclaration" && node.kind === "const") {
      for (const decl of node.declarations ?? []) {
        if (decl.id?.type === "Identifier" && decl.init) {
          let list = constBindings.get(decl.id.name);
          if (!list) {
            list = [];
            constBindings.set(decl.id.name, list);
          }
          list.push(decl.init);
        }
      }
    }
  });

  const ctx = {
    constBindings,
    createRequireCallables,
    moduleNamespaces,
    customRequireFns,
    builtinModuleFns,
  };

  for (let pass = 0; pass < 3; pass += 1) {
    walkEstree(ast.program, (node) => {
      if (node.type === "ImportDeclaration" && node.importKind !== "type") {
        const spec = node.source?.value;
        if (typeof spec === "string" && MODULE_LOADER_NAMES.has(stripSpecifierQuery(spec))) {
          for (const item of node.specifiers ?? []) {
            if (
              item.type === "ImportNamespaceSpecifier" ||
              item.type === "ImportDefaultSpecifier"
            ) {
              moduleNamespaces.add(item.local.name);
            } else if (item.type === "ImportSpecifier" && item.importKind !== "type") {
              const imported =
                item.imported.type === "Identifier"
                  ? item.imported.name
                  : String(item.imported.value);
              if (imported === "default") moduleNamespaces.add(item.local.name);
              if (imported === "createRequire") createRequireCallables.add(item.local.name);
            }
          }
        }
        return;
      }

      if (
        node.type === "TSImportEqualsDeclaration" &&
        node.importKind !== "type" &&
        node.moduleReference?.type === "TSExternalModuleReference" &&
        node.id?.type === "Identifier"
      ) {
        const specs = evalStaticStrings(node.moduleReference.expression, constBindings);
        if (specs.some((spec) => MODULE_LOADER_NAMES.has(stripSpecifierQuery(spec)))) {
          moduleNamespaces.add(node.id.name);
        }
        return;
      }

      if (node.type === "VariableDeclarator" && node.init) {
        const init = unwrapExpr(node.init);
        if (isProcessObject(init) && node.id?.type === "ObjectPattern") {
          for (const prop of node.id.properties ?? []) {
            if (objectPatternPropertyKey(prop) === "getBuiltinModule") {
              const target = unwrapBindingTarget(prop.value);
              if (target) builtinModuleFns.add(target);
            }
          }
        }
        if (
          init?.type === "MemberExpression" &&
          memberPropertyName(init) === "getBuiltinModule" &&
          isProcessObject(init.object) &&
          node.id?.type === "Identifier"
        ) {
          builtinModuleFns.add(node.id.name);
        }

        const loadedSpecs = unwrapModuleSpecifiers(node.init, ctx);
        const loadsModule = loadedSpecs.some((spec) =>
          MODULE_LOADER_NAMES.has(stripSpecifierQuery(spec)),
        );
        if (loadsModule) {
          if (node.id?.type === "Identifier") {
            moduleNamespaces.add(node.id.name);
          } else if (node.id?.type === "ObjectPattern") {
            for (const prop of node.id.properties ?? []) {
              const key = objectPatternPropertyKey(prop);
              const target = unwrapBindingTarget(prop.value);
              if (key === "createRequire" && target) createRequireCallables.add(target);
              if (key === "default" && target) moduleNamespaces.add(target);
            }
          }
        }

        if (node.id?.type === "Identifier" && isCreateRequireCall(node.init, ctx)) {
          customRequireFns.add(node.id.name);
        }
      }
    });
  }

  return ctx;
}

function extractModuleReferences(ast, ctx) {
  const refs = [];
  walkEstree(ast.program, (node) => {
    if (node.type === "ImportDeclaration" && typeof node.source?.value === "string") {
      refs.push({ specifier: node.source.value, offset: node.source.start ?? node.start ?? 0 });
      return;
    }
    if (
      (node.type === "ExportNamedDeclaration" || node.type === "ExportAllDeclaration") &&
      typeof node.source?.value === "string"
    ) {
      refs.push({ specifier: node.source.value, offset: node.source.start ?? node.start ?? 0 });
      return;
    }
    if (
      node.type === "TSImportEqualsDeclaration" &&
      node.moduleReference?.type === "TSExternalModuleReference"
    ) {
      for (const spec of evalStaticStrings(node.moduleReference.expression, ctx.constBindings)) {
        refs.push({ specifier: spec, offset: node.moduleReference.start ?? node.start ?? 0 });
      }
      return;
    }
    if (node.type === "TSImportType") {
      for (const spec of evalStaticStrings(node.source ?? node.argument, ctx.constBindings)) {
        refs.push({ specifier: spec, offset: node.start ?? 0 });
      }
      return;
    }
    if (node.type === "ImportExpression") {
      for (const spec of evalStaticStrings(node.source, ctx.constBindings)) {
        refs.push({ specifier: spec, offset: node.source?.start ?? node.start ?? 0 });
      }
      return;
    }
    if (node.type === "CallExpression") {
      const callee = unwrapExpr(node.callee);
      if (isRequireLikeCall(callee, ctx)) {
        for (const spec of evalStaticStrings(node.arguments?.[0], ctx.constBindings)) {
          refs.push({ specifier: spec, offset: node.arguments?.[0]?.start ?? node.start ?? 0 });
        }
        return;
      }
      if (isGetBuiltinModuleCall(callee, ctx.builtinModuleFns)) {
        for (const spec of evalStaticStrings(node.arguments?.[0], ctx.constBindings)) {
          const normalized = spec.startsWith("node:") ? spec : `node:${spec}`;
          refs.push({
            specifier: normalized,
            offset: node.arguments?.[0]?.start ?? node.start ?? 0,
          });
        }
      }
    }
  });
  return refs;
}

function stripSpecifierQuery(specifier) {
  if (specifier.startsWith("#")) {
    const qIdx = specifier.indexOf("?");
    return qIdx === -1 ? specifier : specifier.slice(0, qIdx);
  }
  const idx = specifier.search(/[?#]/);
  return idx === -1 ? specifier : specifier.slice(0, idx);
}

function builtinRoot(cleanSpecifier) {
  const withoutPrefix = cleanSpecifier.startsWith("node:")
    ? cleanSpecifier.slice(5)
    : cleanSpecifier;
  const slashIdx = withoutPrefix.indexOf("/");
  return slashIdx === -1 ? withoutPrefix : withoutPrefix.slice(0, slashIdx);
}

function isNodeBuiltinSpecifier(cleanSpecifier) {
  if (cleanSpecifier.startsWith("node:")) return true;
  return ALL_NODE_BUILTINS.has(builtinRoot(cleanSpecifier));
}

function resolveRelativeSpecifier(relPosix, cleanSpecifier) {
  if (!cleanSpecifier.startsWith(".")) return null;
  const normalizedSpec = cleanSpecifier.replaceAll("\\", "/");
  return posix.normalize(posix.join(posix.dirname(relPosix), normalizedSpec));
}

function matchesPackagePrefix(cleanSpecifier, pkg) {
  return cleanSpecifier === pkg || cleanSpecifier.startsWith(`${pkg}/`);
}

function checkLayerSpecifier(layer, relPosix, rawSpecifier) {
  const clean = stripSpecifierQuery(rawSpecifier);
  const resolvedRel = resolveRelativeSpecifier(relPosix, clean);

  if (layer === "renderer") {
    if (matchesPackagePrefix(clean, "electron")) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON,
        message: `Renderer module must not import "${rawSpecifier}"`,
      };
    }
    if (isNodeBuiltinSpecifier(clean)) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        message: `Renderer module must not import Node built-in "${rawSpecifier}"`,
      };
    }
    if (
      matchesPackagePrefix(clean, "@codeden/server") ||
      matchesPackagePrefix(clean, "@codeden/runner") ||
      matchesPackagePrefix(clean, "@codeden/desktop") ||
      matchesPackagePrefix(clean, "@codeden/providers") ||
      matchesPackagePrefix(clean, "@codeden/cli")
    ) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        message: `Renderer module must not import backend/desktop package "${rawSpecifier}"`,
      };
    }
    if (
      resolvedRel !== null &&
      resolvedRel !== "apps/web" &&
      !resolvedRel.startsWith("apps/web/") &&
      !resolvedRel.startsWith("docs/") &&
      !resolvedRel.startsWith("packages/contracts/")
    ) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        message: `Renderer relative import "${rawSpecifier}" escapes into "${resolvedRel}"`,
      };
    }
    return null;
  }

  if (layer === "preload") {
    if (isNodeBuiltinSpecifier(clean)) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO,
        message: `Preload module must not import Node built-in "${rawSpecifier}"`,
      };
    }
    if (resolvedRel !== null) {
      if (
        !resolvedRel.startsWith("apps/desktop/src/preload/") &&
        !resolvedRel.startsWith("apps/desktop/src/shared/")
      ) {
        return {
          ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT,
          message: `Preload relative import "${rawSpecifier}" crosses into "${resolvedRel}"`,
        };
      }
      return null;
    }
    if (
      !matchesPackagePrefix(clean, "electron") &&
      !matchesPackagePrefix(clean, "@codeden/contracts")
    ) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT,
        message: `Preload module must only import electron, @codeden/contracts, or shared channels (got "${rawSpecifier}")`,
      };
    }
    return null;
  }

  if (layer === "main") {
    if (
      matchesPackagePrefix(clean, "react") ||
      matchesPackagePrefix(clean, "react-dom") ||
      matchesPackagePrefix(clean, "@codeden/web")
    ) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_RENDERER_IMPORT,
        message: `Main process module must not import renderer package "${rawSpecifier}"`,
      };
    }
    if (
      resolvedRel !== null &&
      (resolvedRel === "apps/web" || resolvedRel.startsWith("apps/web/"))
    ) {
      return {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_RENDERER_IMPORT,
        message: `Main process relative import "${rawSpecifier}" crosses into "${resolvedRel}"`,
      };
    }
  }

  return null;
}

function isSyncIoModuleExpr(rawNode, ctx, syncNamespaces, shadowed) {
  const node = unwrapExpr(rawNode);
  if (!node) return false;
  if (node.type === "Identifier" && !shadowed.has(node.name) && syncNamespaces.has(node.name)) {
    return true;
  }
  if (node.type === "MemberExpression" && memberPropertyName(node) === "default") {
    return isSyncIoModuleExpr(node.object, ctx, syncNamespaces, shadowed);
  }
  const specs = unwrapModuleSpecifiers(node, ctx);
  return specs.some((spec) => SYNC_IO_SOURCE_MODULES.has(stripSpecifierQuery(spec)));
}

function resolveSyncIoExprName(rawNode, ctx, syncCallables, syncNamespaces, shadowed) {
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "Identifier" && !shadowed.has(node.name)) {
    return syncCallables.get(node.name) ?? null;
  }
  if (node.type === "MemberExpression") {
    const prop = memberPropertyName(node);
    if (prop && FUNCTION_INVOKE_PROPS.has(prop)) {
      return resolveSyncIoExprName(node.object, ctx, syncCallables, syncNamespaces, shadowed);
    }
    if (
      prop &&
      BLOCKING_SYNC_IO_FNS.has(prop) &&
      isSyncIoModuleExpr(node.object, ctx, syncNamespaces, shadowed)
    ) {
      return prop;
    }
  }
  if (node.type === "CallExpression") {
    const callee = unwrapExpr(node.callee);
    if (callee?.type === "MemberExpression" && memberPropertyName(callee) === "bind") {
      return resolveSyncIoExprName(callee.object, ctx, syncCallables, syncNamespaces, shadowed);
    }
  }
  return null;
}

function collectBlockingSyncIoViolations(ast, source, relPosix, ctx) {
  const syncCallables = new Map();
  const syncNamespaces = new Set();
  const emptyShadow = new Set();

  for (let pass = 0; pass < 3; pass += 1) {
    walkEstreeWithShadows(ast.program, (node, shadowed) => {
      if (node.type === "ImportDeclaration" && node.importKind !== "type") {
        const spec = node.source?.value;
        if (typeof spec !== "string" || !SYNC_IO_SOURCE_MODULES.has(stripSpecifierQuery(spec))) {
          return;
        }
        for (const item of node.specifiers ?? []) {
          if (item.type === "ImportDefaultSpecifier" || item.type === "ImportNamespaceSpecifier") {
            syncNamespaces.add(item.local.name);
          } else if (item.type === "ImportSpecifier" && item.importKind !== "type") {
            const imported =
              item.imported.type === "Identifier"
                ? item.imported.name
                : String(item.imported.value);
            if (imported === "default") syncNamespaces.add(item.local.name);
            else if (BLOCKING_SYNC_IO_FNS.has(imported)) {
              syncCallables.set(item.local.name, imported);
            }
          }
        }
        return;
      }

      if (
        node.type === "TSImportEqualsDeclaration" &&
        node.importKind !== "type" &&
        node.moduleReference?.type === "TSExternalModuleReference" &&
        node.id?.type === "Identifier"
      ) {
        const specs = evalStaticStrings(node.moduleReference.expression, ctx.constBindings);
        if (specs.some((spec) => SYNC_IO_SOURCE_MODULES.has(stripSpecifierQuery(spec)))) {
          syncNamespaces.add(node.id.name);
        }
        return;
      }

      if (node.type === "VariableDeclarator" && node.init) {
        if (isSyncIoModuleExpr(node.init, ctx, syncNamespaces, shadowed)) {
          if (node.id?.type === "Identifier") {
            syncNamespaces.add(node.id.name);
          } else if (node.id?.type === "ObjectPattern") {
            for (const prop of node.id.properties ?? []) {
              const keyName = objectPatternPropertyKey(prop);
              const targetName = unwrapBindingTarget(prop.value);
              if (!targetName) continue;
              if (keyName === "default") syncNamespaces.add(targetName);
              else if (keyName && BLOCKING_SYNC_IO_FNS.has(keyName)) {
                syncCallables.set(targetName, keyName);
              }
            }
          }
          return;
        }
        if (node.id?.type === "Identifier") {
          const resolvedFn = resolveSyncIoExprName(
            node.init,
            ctx,
            syncCallables,
            syncNamespaces,
            shadowed,
          );
          if (resolvedFn) syncCallables.set(node.id.name, resolvedFn);
        }
        return;
      }

      if (node.type === "AssignmentExpression" && node.left?.type === "Identifier") {
        if (isSyncIoModuleExpr(node.right, ctx, syncNamespaces, shadowed)) {
          syncNamespaces.add(node.left.name);
          return;
        }
        const resolvedFn = resolveSyncIoExprName(
          node.right,
          ctx,
          syncCallables,
          syncNamespaces,
          shadowed,
        );
        if (resolvedFn) syncCallables.set(node.left.name, resolvedFn);
      }
    });
  }

  const violations = [];
  walkEstreeWithShadows(
    ast.program,
    (node, shadowed) => {
      if (node.type !== "CallExpression") return;
      const syncName = resolveSyncIoExprName(
        node.callee,
        ctx,
        syncCallables,
        syncNamespaces,
        shadowed,
      );
      if (syncName) {
        const pos = positionAt(source, node.start ?? 0);
        violations.push({
          ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
          file: relPosix,
          line: pos.line,
          column: pos.column,
          specifier: syncName,
          message: `Blocking sync I/O "${syncName}" called in interactive main-process path`,
          remediation: REMEDIATION[ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO],
        });
      }
    },
    emptyShadow,
  );

  return violations;
}

export function scanSourceForElectronBoundaries(source, relPosix, options = {}) {
  const normalizedRel = relPosix.replaceAll("\\", "/");
  const layer = classifyLayer(normalizedRel);
  if (layer === null) return [];

  const allowlist = options.mainSyncIoAllowlist ?? DEFAULT_MAIN_SYNC_IO_ALLOWLIST;
  const parseSync = getAstParseSync();
  const ast = parseSync(parserFilenameFor(normalizedRel), source);
  const violations = [];

  if (Array.isArray(ast.errors) && ast.errors.length > 0) {
    const firstErr = ast.errors[0];
    const pos = positionAt(source, firstErr?.labels?.[0]?.start ?? 0);
    violations.push({
      ruleId: ELECTRON_BOUNDARY_RULES.PARSE_ERROR,
      file: normalizedRel,
      line: pos.line,
      column: pos.column,
      specifier: normalizedRel,
      message: `Syntax error prevented boundary analysis: ${firstErr?.message ?? "parse failed"}`,
      remediation: REMEDIATION[ELECTRON_BOUNDARY_RULES.PARSE_ERROR],
    });
    return violations;
  }

  const ctx = collectModuleContext(ast);
  const refs = extractModuleReferences(ast, ctx);
  for (const ref of refs) {
    const match = checkLayerSpecifier(layer, normalizedRel, ref.specifier);
    if (match) {
      const pos = positionAt(source, ref.offset);
      violations.push({
        ruleId: match.ruleId,
        file: normalizedRel,
        line: pos.line,
        column: pos.column,
        specifier: ref.specifier,
        message: match.message,
        remediation: REMEDIATION[match.ruleId],
      });
    }
  }

  if (layer === "main" && !allowlist.has(normalizedRel)) {
    violations.push(...collectBlockingSyncIoViolations(ast, source, normalizedRel, ctx));
  }

  return sortViolations(violations);
}

function sortViolations(violations) {
  return [...violations].sort((a, b) => {
    if (a.file !== b.file) return a.file < b.file ? -1 : 1;
    if (a.line !== b.line) return a.line - b.line;
    if (a.column !== b.column) return a.column - b.column;
    if (a.ruleId !== b.ruleId) return a.ruleId < b.ruleId ? -1 : 1;
    return a.specifier < b.specifier ? -1 : a.specifier > b.specifier ? 1 : 0;
  });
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
      if (!SKIP_DIRS.has(entry.name)) {
        walkDirectory(rootDir, fullPath, out);
      }
      continue;
    }
    if (!entry.isFile()) continue;
    const relPosix = relative(rootDir, fullPath).replaceAll("\\", "/");
    if (isCheckableSourceFile(relPosix)) {
      out.push({ fullPath, relPosix });
    }
  }
}

function collectDiffFiles(rootDir, baseRef) {
  if (typeof baseRef !== "string" || baseRef.trim().length === 0 || baseRef.startsWith("-")) {
    throw new Error(`Invalid --diff base ref: ${String(baseRef)}`);
  }
  if (/[\0\r\n]/.test(baseRef)) {
    throw new Error("Invalid control character in --diff base ref");
  }
  const gitTopLevel = realpathSync(
    execFileSync("git", ["rev-parse", "--show-toplevel"], {
      cwd: rootDir,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).replace(/[\r\n]+$/, ""),
  );
  const diffOut = execFileSync(
    "git",
    ["diff", "--name-only", "-z", "--no-relative", "--diff-filter=ACMR", baseRef, "--", "."],
    {
      cwd: rootDir,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  const untrackedOut = execFileSync(
    "git",
    ["ls-files", "--others", "--exclude-standard", "--full-name", "-z", "--", "."],
    {
      cwd: rootDir,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    },
  );

  const seen = new Set();
  const files = [];
  for (const rawEntry of [...diffOut.split("\0"), ...untrackedOut.split("\0")]) {
    if (!rawEntry) continue;
    const absFromGit = resolve(gitTopLevel, rawEntry);
    const relFromRoot = relative(rootDir, absFromGit).replaceAll("\\", "/");
    if (relFromRoot.startsWith("..") || seen.has(relFromRoot)) continue;
    if (!isCheckableSourceFile(relFromRoot)) continue;
    let stats;
    try {
      stats = statSync(absFromGit);
    } catch {
      continue;
    }
    if (!stats.isFile()) continue;
    seen.add(relFromRoot);
    files.push({ fullPath: absFromGit, relPosix: relFromRoot });
  }
  return files.sort((a, b) => (a.relPosix < b.relPosix ? -1 : a.relPosix > b.relPosix ? 1 : 0));
}

export function scanElectronBoundaries(options = {}) {
  const rawRoot = resolve(options.rootDir ?? fileURLToPath(new URL("..", import.meta.url)));
  if (!statSync(rawRoot).isDirectory()) {
    throw new Error(`lint-electron-boundaries: target is not a directory: ${rawRoot}`);
  }
  const rootDir = realpathSync(rawRoot);
  const allowlist = options.mainSyncIoAllowlist ?? DEFAULT_MAIN_SYNC_IO_ALLOWLIST;
  const files = [];
  if (options.diffBase) {
    files.push(...collectDiffFiles(rootDir, options.diffBase));
  } else {
    for (const sub of LAYER_ROOTS) {
      walkDirectory(rootDir, join(rootDir, sub), files);
    }
  }

  const violations = [];
  for (const { fullPath, relPosix } of files) {
    const raw = readFileSync(fullPath, "utf8");
    violations.push(
      ...scanSourceForElectronBoundaries(raw, relPosix, { mainSyncIoAllowlist: allowlist }),
    );
  }

  const sorted = sortViolations(violations);
  const byRule = {};
  for (const v of sorted) {
    byRule[v.ruleId] = (byRule[v.ruleId] ?? 0) + 1;
  }

  return {
    ok: sorted.length === 0,
    root: rootDir,
    mode: options.diffBase ? "diff" : "full",
    baseRef: options.diffBase ?? null,
    scannedFiles: files.length,
    allowlistedMainSyncIo: [...allowlist].sort(),
    summary: {
      total: sorted.length,
      byRule,
    },
    violations: sorted,
  };
}

function parseCliArgs(argv) {
  let rootDir = fileURLToPath(new URL("..", import.meta.url));
  let json = false;
  let diffBase = null;
  let useDefaultAllowlist = true;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--json") {
      json = true;
    } else if (arg === "--no-default-allowlist") {
      useDefaultAllowlist = false;
    } else if (arg === "--root") {
      const next = argv[i + 1];
      if (!next || next.startsWith("-")) {
        throw new Error("Missing value for --root");
      }
      rootDir = resolve(next);
      i += 1;
    } else if (arg === "--diff") {
      const next = argv[i + 1];
      if (!next || next.startsWith("-")) {
        throw new Error(`Invalid --diff base ref: ${String(next ?? "")}`);
      }
      diffBase = next;
      i += 1;
    } else {
      throw new Error(`Unknown CLI option: ${arg}`);
    }
  }

  return { rootDir, json, diffBase, useDefaultAllowlist };
}

function formatHumanReport(report) {
  if (report.violations.length === 0) {
    return `lint-electron-boundaries: OK (${report.scannedFiles} files scanned, 0 violations, mode=${report.mode})`;
  }
  const lines = [
    `lint-electron-boundaries: FAILED (${report.violations.length} violation(s) across ${report.scannedFiles} file(s), mode=${report.mode})`,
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
    const report = scanElectronBoundaries({
      rootDir: cli.rootDir,
      diffBase: cli.diffBase,
      mainSyncIoAllowlist: cli.useDefaultAllowlist ? DEFAULT_MAIN_SYNC_IO_ALLOWLIST : new Set(),
    });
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
      `lint-electron-boundaries: ${error instanceof Error ? error.message : String(error)}\n`,
    );
    process.exit(2);
  }
}
