import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { basename, dirname, extname, join, posix, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

let cachedParseSync = null;

function getAstParseSync() {
  if (cachedParseSync) return cachedParseSync;
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("lint-single-core: rolldown/experimental parseSync unavailable");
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
  return getAstParseSync()(parserFilenameFor(relPosix), source);
}

export const SINGLE_CORE_RULES = Object.freeze([
  "no-af-spawn-outside-bridge",
  "no-agent-flow-write",
  "no-direct-af-import-in-bots",
  "no-static-extension-import",
  "no-extension-process-or-core-import",
]);

const AF_SPAWN_ALLOWLIST = new Set([
  "apps/server/src/af/invoke.ts",
  "scripts/lint-af-boundaries.mjs",
  "scripts/lint-single-core.mjs",
]);

const GLOBAL_SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".git",
  ".turbo",
  "drizzle",
  "__tests__",
]);
const PACKAGE_TEST_DIR_RE = /^(?:apps|packages)\/[^/]+\/(?:test|tests|e2e|fixtures)(?:\/|$)/;

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".mjs", ".js", ".cjs"]);
const PROCESS_MODULE_SPECIFIER_RE = /^(?:node:)?child_process$|^cross-spawn$|^execa(?:\/.*)?$/;
const FS_MODULE_SPECIFIER_RE = /^(?:node:)?fs(?:\/promises)?$/;

const CP_EXEC_FNS = new Set([
  "spawn",
  "spawnSync",
  "exec",
  "execSync",
  "execFile",
  "execFileSync",
  "fork",
  "execa",
  "execaSync",
  "execaCommand",
  "execaCommandSync",
  "crossSpawn",
  "$",
]);

const FS_WRITE_FNS = new Set([
  "writeFile",
  "writeFileSync",
  "appendFile",
  "appendFileSync",
  "rename",
  "renameSync",
  "rm",
  "rmSync",
  "rmdir",
  "rmdirSync",
  "unlink",
  "unlinkSync",
  "truncate",
  "truncateSync",
  "mkdir",
  "mkdirSync",
  "cp",
  "cpSync",
  "copyFile",
  "copyFileSync",
  "symlink",
  "symlinkSync",
  "link",
  "linkSync",
  "chmod",
  "chmodSync",
  "chown",
  "chownSync",
  "lchown",
  "lchownSync",
  "utimes",
  "utimesSync",
  "lutimes",
  "open",
  "openSync",
  "createWriteStream",
]);

const AF_LEDGER_EXACT_TOKENS = new Set([
  ".agent-flow",
  "agent-flow",
  "ledger.jsonl",
  "control.jsonl",
  "abort.intent",
  "aborted.json",
  "tools.lock.json",
  "run.lock",
]);

const AF_LEDGER_FRAGMENT_RE =
  /(?:^|[\\/])\.?agent-flow(?:[\\/]|$)|(?:^|[\\/])(?:ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|tools\.lock\.json|run\.lock)(?:$|[\\/])/i;

const AF_COMPOSITIONS_WRITE_FILE = "apps/server/src/af/compositions.ts";
const AF_COMPOSITIONS_FRAGMENT_RE = /(?:^|[\\/])(?:\.agent-flow[\\/])?compositions(?:$|[\\/])/i;
const AF_PROTECTED_STATE_FRAGMENT_RE =
  /(?:^|[\\/])(?:runs|kit|project\.json|ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|tools\.lock\.json|run\.lock)(?:$|[\\/])/i;

const SHELL_PREFIX_WORDS = new Set([
  "exec",
  "command",
  "env",
  "nohup",
  "time",
  "nice",
  "sudo",
  "npx",
  "pnpx",
  "bunx",
]);

const SHELL_PREFIX_FLAG_WITH_ARG = new Set(["-u", "-g", "-C", "-n", "-p", "--user", "--group"]);

function shouldCheckFile(relPosix) {
  if (
    relPosix.endsWith(".d.ts") ||
    relPosix.endsWith(".d.mts") ||
    relPosix.includes(".test.") ||
    relPosix.includes(".spec.")
  ) {
    return false;
  }
  if (PACKAGE_TEST_DIR_RE.test(relPosix)) return false;
  if (
    !relPosix.startsWith("apps/") &&
    !relPosix.startsWith("packages/") &&
    !relPosix.startsWith("extensions/")
  ) {
    return false;
  }
  return CHECKED_EXTENSIONS.has(extname(relPosix));
}

function collectScopedSourceFiles(rootDir, currentDir = rootDir, out = [], relBase = rootDir) {
  for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
    const fullPath = join(currentDir, entry.name);
    const relPosix = relative(relBase, fullPath).replaceAll("\\", "/");
    if (entry.isDirectory()) {
      if (GLOBAL_SKIP_DIRS.has(entry.name)) continue;
      if (PACKAGE_TEST_DIR_RE.test(`${relPosix}/`)) continue;
      collectScopedSourceFiles(rootDir, fullPath, out, relBase);
      continue;
    }
    if (!entry.isFile()) continue;
    if (shouldCheckFile(relPosix)) {
      out.push({ fullPath, relPosix });
    }
  }
  if (currentDir === rootDir && basename(rootDir) === "app") {
    const parentRoot = resolve(rootDir, "..");
    const siblingExtensions = join(parentRoot, "extensions");
    if (existsSync(siblingExtensions) && statSync(siblingExtensions).isDirectory()) {
      collectScopedSourceFiles(rootDir, siblingExtensions, out, parentRoot);
    }
  }
  return out;
}

function lineNumberAt(text, index) {
  let line = 1;
  const bound = Math.min(index, text.length);
  for (let i = 0; i < bound; i += 1) {
    if (text.charCodeAt(i) === 0x0a) line += 1;
  }
  return line;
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

function unwrapExpr(node) {
  let cur = node;
  while (
    cur &&
    (cur.type === "ChainExpression" ||
      cur.type === "ParenthesizedExpression" ||
      cur.type === "TSAsExpression" ||
      cur.type === "TSSatisfiesExpression" ||
      cur.type === "TSNonNullExpression" ||
      cur.type === "TSTypeAssertion")
  ) {
    cur = cur.expression;
  }
  return cur;
}

function memberPropertyName(memberNode) {
  if (memberNode?.type !== "MemberExpression") return null;
  if (!memberNode.computed && memberNode.property?.type === "Identifier") {
    return memberNode.property.name;
  }
  if (
    memberNode.computed &&
    memberNode.property?.type === "Literal" &&
    typeof memberNode.property.value === "string"
  ) {
    return memberNode.property.value;
  }
  return null;
}

function evalStaticString(rawNode, constBindings, depth = 0) {
  if (!rawNode || depth > 6) return null;
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "Identifier") {
    const init = constBindings.get(node.name);
    return init ? evalStaticString(init, constBindings, depth + 1) : null;
  }
  if (node.type === "BinaryExpression" && node.operator === "+") {
    const left = evalStaticString(node.left, constBindings, depth + 1);
    const right = evalStaticString(node.right, constBindings, depth + 1);
    if (left !== null && right !== null) return left + right;
    return null;
  }
  if (node.type === "TemplateLiteral") {
    let acc = "";
    const quasis = node.quasis ?? [];
    const exprs = node.expressions ?? [];
    for (let i = 0; i < quasis.length; i += 1) {
      acc += quasis[i]?.value?.cooked ?? quasis[i]?.value?.raw ?? "";
      if (i < exprs.length) {
        const part = evalStaticString(exprs[i], constBindings, depth + 1);
        if (part === null) return null;
        acc += part;
      }
    }
    return acc;
  }
  if (
    node.type === "CallExpression" &&
    node.callee?.type === "MemberExpression" &&
    memberPropertyName(node.callee) === "join"
  ) {
    const sep =
      node.arguments?.length > 0
        ? (evalStaticString(node.arguments[0], constBindings, depth + 1) ?? "")
        : ",";
    const arr = unwrapExpr(node.callee.object);
    if (arr?.type === "ArrayExpression") {
      const parts = [];
      for (const el of arr.elements ?? []) {
        const s = evalStaticString(el, constBindings, depth + 1);
        if (s === null) return null;
        parts.push(s);
      }
      return parts.join(sep);
    }
  }
  if (
    node.type === "NewExpression" &&
    unwrapExpr(node.callee)?.type === "Identifier" &&
    unwrapExpr(node.callee).name === "URL"
  ) {
    return evalStaticString(node.arguments?.[0], constBindings, depth + 1);
  }
  return null;
}

function collectStringFragments(rawNode, constBindings, out, depth = 0) {
  if (!rawNode || depth > 6) return;
  const node = unwrapExpr(rawNode);
  if (!node) return;
  const evaluated = evalStaticString(node, constBindings, depth);
  if (evaluated !== null) {
    out.push(evaluated);
    return;
  }
  if (node.type === "TemplateLiteral") {
    let combined = "";
    for (const quasi of node.quasis ?? []) {
      const text = quasi.value?.cooked ?? quasi.value?.raw ?? "";
      if (text) {
        out.push(text);
        combined += text;
      }
    }
    if (combined) out.push(combined);
    for (const expr of node.expressions ?? []) {
      collectStringFragments(expr, constBindings, out, depth + 1);
    }
    return;
  }
  if (node.type === "Identifier") {
    const init = constBindings.get(node.name);
    if (init) collectStringFragments(init, constBindings, out, depth + 1);
    return;
  }
  if (node.type === "BinaryExpression" && node.operator === "+") {
    collectStringFragments(node.left, constBindings, out, depth + 1);
    collectStringFragments(node.right, constBindings, out, depth + 1);
    return;
  }
  if (node.type === "SpreadElement") {
    collectStringFragments(node.argument, constBindings, out, depth + 1);
    return;
  }
  if (node.type === "ArrayExpression") {
    for (const elem of node.elements ?? []) {
      collectStringFragments(elem, constBindings, out, depth + 1);
    }
    return;
  }
  if (node.type === "NewExpression" || node.type === "CallExpression") {
    for (const arg of node.arguments ?? []) {
      collectStringFragments(arg, constBindings, out, depth + 1);
    }
  }
}

function isAllowedCompositionsWrite(relPosix, fragments) {
  if (relPosix !== AF_COMPOSITIONS_WRITE_FILE) return false;
  let hasCompositions = false;
  for (const raw of fragments) {
    const normalized = raw.trim().toLowerCase();
    if (!normalized) continue;
    if (
      (normalized !== ".agent-flow" &&
        normalized !== "agent-flow" &&
        AF_LEDGER_EXACT_TOKENS.has(normalized)) ||
      AF_PROTECTED_STATE_FRAGMENT_RE.test(normalized)
    ) {
      return false;
    }
    if (AF_COMPOSITIONS_FRAGMENT_RE.test(normalized)) {
      hasCompositions = true;
    }
  }
  return hasCompositions;
}

function fragmentsReferenceAfLedger(fragments, relPosix = "") {
  if (isAllowedCompositionsWrite(relPosix, fragments)) return false;
  for (const raw of fragments) {
    const normalized = raw.trim().toLowerCase();
    if (!normalized) continue;
    if (AF_LEDGER_EXACT_TOKENS.has(normalized)) return true;
    if (AF_LEDGER_FRAGMENT_RE.test(normalized)) return true;
  }
  return false;
}

function isAfBinaryBasename(token) {
  const base = (token.split(/[\\/]/).pop() ?? "").replace(/\.(?:exe|cmd|bat)$/i, "");
  return base === "af" || base === "afx";
}

function fragmentInvokesAfBinary(raw, depth = 0) {
  if (depth > 4) return false;
  const trimmed = raw.trim();
  if (!trimmed) return false;
  if (isAfBinaryBasename(trimmed)) return true;

  const dashCRe = /(?:^|\s)-[A-Za-z]*c\s+("([^"\\]|\\.)*"|'([^'\\]|\\.)*')/g;
  for (const match of trimmed.matchAll(dashCRe)) {
    const quoted = match[1] ?? "";
    const inner = quoted.length >= 2 ? quoted.slice(1, -1) : quoted;
    if (fragmentInvokesAfBinary(inner, depth + 1)) return true;
  }

  const segments = trimmed.split(/(?:&&|\|\||[;|\n\r`()]|\$\()/);
  for (const seg of segments) {
    const words = seg.trim().split(/\s+/).filter(Boolean);
    let expectFlagArg = false;
    let inPrefix = true;
    for (let i = 0; i < words.length; i += 1) {
      const clean = (words[i] ?? "").replace(/^["']|["']$/g, "");
      if (!clean) continue;
      if (expectFlagArg) {
        expectFlagArg = false;
        continue;
      }
      if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(clean)) continue;
      const base = (clean.split(/[\\/]/).pop() ?? "").toLowerCase();
      if (inPrefix && SHELL_PREFIX_WORDS.has(base)) {
        continue;
      }
      if (inPrefix && clean === "pnpm" && (words[i + 1] ?? "") === "exec") {
        i += 1;
        continue;
      }
      if (inPrefix && clean.startsWith("-")) {
        if (SHELL_PREFIX_FLAG_WITH_ARG.has(clean)) {
          expectFlagArg = true;
        }
        continue;
      }
      if (isAfBinaryBasename(clean)) return true;
      inPrefix = false;
      break;
    }
  }
  return false;
}

function isReadOnlyOpenMode(callNode, constBindings) {
  const mode = evalStaticString(callNode.arguments?.[1], constBindings);
  return mode === "r";
}

function extractRequireFnNames(ast) {
  const names = new Set(["require"]);
  walkEstree(ast.program, (node) => {
    if (node.type === "VariableDeclarator" && node.id?.type === "Identifier" && node.init) {
      const init = unwrapExpr(node.init);
      if (init?.type === "CallExpression") {
        const callee = unwrapExpr(init.callee);
        const isCreateRequire =
          (callee?.type === "Identifier" && callee.name === "createRequire") ||
          (callee?.type === "MemberExpression" && memberPropertyName(callee) === "createRequire");
        if (isCreateRequire) {
          names.add(node.id.name);
        }
      }
    }
  });
  return names;
}

function extractModuleLoadSpecifier(rawNode, constBindings, requireNames) {
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "AwaitExpression") {
    return extractModuleLoadSpecifier(node.argument, constBindings, requireNames);
  }
  if (node.type === "ImportExpression") {
    return evalStaticString(node.source, constBindings);
  }
  if (node.type === "CallExpression") {
    const callee = unwrapExpr(node.callee);
    if (callee?.type === "Identifier" && requireNames.has(callee.name)) {
      return evalStaticString(node.arguments?.[0], constBindings);
    }
    if (
      callee?.type === "MemberExpression" &&
      (memberPropertyName(callee) === "require" ||
        memberPropertyName(callee) === "getBuiltinModule")
    ) {
      return evalStaticString(node.arguments?.[0], constBindings);
    }
    if (
      callee?.type === "CallExpression" &&
      ((unwrapExpr(callee.callee)?.type === "Identifier" &&
        unwrapExpr(callee.callee).name === "createRequire") ||
        (unwrapExpr(callee.callee)?.type === "MemberExpression" &&
          memberPropertyName(unwrapExpr(callee.callee)) === "createRequire"))
    ) {
      return evalStaticString(node.arguments?.[0], constBindings);
    }
  }
  return null;
}

function registerPatternBindings(
  pattern,
  spec,
  cpCallables,
  cpNamespaces,
  fsCallables,
  fsNamespaces,
) {
  if (!pattern) return;
  if (pattern.type === "Identifier") {
    if (PROCESS_MODULE_SPECIFIER_RE.test(spec)) {
      if (/^(?:node:)?child_process$/.test(spec)) cpNamespaces.add(pattern.name);
      else cpCallables.set(pattern.name, spec);
    }
    if (FS_MODULE_SPECIFIER_RE.test(spec)) {
      fsNamespaces.add(pattern.name);
    }
    return;
  }
  if (pattern.type !== "ObjectPattern") return;
  for (const prop of pattern.properties ?? []) {
    if (prop.type !== "Property") continue;
    const keyName =
      prop.key?.type === "Identifier"
        ? prop.key.name
        : prop.key?.type === "Literal" && typeof prop.key.value === "string"
          ? prop.key.value
          : null;
    const valueTarget = prop.value?.type === "AssignmentPattern" ? prop.value.left : prop.value;
    const localName = valueTarget?.type === "Identifier" ? valueTarget.name : null;
    if (!keyName || !localName) continue;
    if (PROCESS_MODULE_SPECIFIER_RE.test(spec) && CP_EXEC_FNS.has(keyName)) {
      cpCallables.set(localName, keyName);
    }
    if (FS_MODULE_SPECIFIER_RE.test(spec)) {
      if (keyName === "promises") {
        fsNamespaces.add(localName);
      } else if (FS_WRITE_FNS.has(keyName)) {
        fsCallables.set(localName, keyName);
      }
    }
  }
}

function isExtensionPath(relPosix) {
  return relPosix.startsWith("extensions/");
}

function specifierTargetsBuiltinExtension(specifier, relPosix) {
  if (typeof specifier !== "string") return false;
  const trimmed = specifier.trim().replaceAll("\\", "/");
  if (!trimmed) return false;
  if (/(?:^|\/)extensions\/ext-mcp-[a-z0-9-]+(?:\/|$)/i.test(trimmed)) return true;
  if (/^ext-mcp-(?:tasks|skills|files)(?:\/|$)/i.test(trimmed)) return true;
  if (trimmed.startsWith(".")) {
    const resolved = posix.normalize(posix.join(dirname(relPosix), trimmed));
    if (/(?:^|\/)extensions\/ext-mcp-[a-z0-9-]+(?:\/|$)/i.test(resolved)) return true;
  }
  return false;
}

function specifierForbiddenInExtension(specifier, relPosix) {
  if (typeof specifier !== "string") return false;
  const trimmed = specifier.trim().replaceAll("\\", "/");
  if (!trimmed) return false;
  if (PROCESS_MODULE_SPECIFIER_RE.test(trimmed)) return true;
  if (/^(?:node:)?sqlite$/i.test(trimmed)) return true;
  if (/^@codeden\/server(?:\/|$)/i.test(trimmed)) return true;
  if (/(?:^|\/)apps\/(?:server|runner|cli|desktop|web)(?:\/|$)/i.test(trimmed)) return true;
  if (specifierTargetsAfModule(trimmed, relPosix)) return true;
  if (trimmed.startsWith(".")) {
    const resolved = posix.normalize(posix.join(dirname(relPosix), trimmed));
    if (!resolved.startsWith("extensions/")) return true;
  }
  return false;
}

function isBotsPath(relPosix) {
  return /(?:^|\/)bots\//.test(relPosix);
}

function isAfDelegationBotsPath(relPosix) {
  return /(?:^|\/)bots\/af-delegation\//.test(relPosix);
}

function specifierTargetsAfModule(specifier, relPosix) {
  if (typeof specifier !== "string") return false;
  const trimmed = specifier.trim().replaceAll("\\", "/");
  if (!trimmed) return false;
  if (trimmed === "@codeden/server/af-bootstrap") return true;
  if (/^@codeden\/server\/af(?:\/|$)/.test(trimmed)) return true;
  if (/^(?:@|~|#)?\/?src\/af(?:\/|$)/.test(trimmed)) return true;
  if (/^(?:@|~|#)\/af(?:\/|$)/.test(trimmed)) return true;
  if (/^apps\/server\/src\/af(?:\/|$)/.test(trimmed)) return true;
  if (trimmed.startsWith(".")) {
    const resolved = posix.normalize(posix.join(dirname(relPosix), trimmed));
    if (/(?:^|\/)src\/af(?:\/|$)/.test(resolved) || /(?:^|\/)af(?:\/|$)/.test(resolved)) {
      if (!/(?:^|\/)bots\/af-delegation(?:\/|$)/.test(resolved)) {
        return true;
      }
    }
  }
  return false;
}

export function scanSourceForSingleCore(source, relPosix, opts = {}) {
  const enabledRules = new Set(opts.enabledRules ?? SINGLE_CORE_RULES);
  const ast = parseSourceAst(source, relPosix);
  const violations = [];

  const cpCallables = new Map();
  const cpNamespaces = new Set();
  const fsCallables = new Map();
  const fsNamespaces = new Set();
  const constBindings = new Map();
  const requireNames = extractRequireFnNames(ast);

  for (const stmt of ast.program.body ?? []) {
    if (
      stmt.type === "ImportDeclaration" ||
      stmt.type === "ExportNamedDeclaration" ||
      stmt.type === "ExportAllDeclaration"
    ) {
      const spec = stmt.source?.value;
      if (typeof spec !== "string") continue;

      if (
        enabledRules.has("no-direct-af-import-in-bots") &&
        isBotsPath(relPosix) &&
        !isAfDelegationBotsPath(relPosix) &&
        specifierTargetsAfModule(spec, relPosix)
      ) {
        violations.push({
          rule: "no-direct-af-import-in-bots",
          file: relPosix,
          line: lineNumberAt(source, stmt.start ?? 0),
          detail: spec,
        });
      }

      if (
        enabledRules.has("no-static-extension-import") &&
        !isExtensionPath(relPosix) &&
        specifierTargetsBuiltinExtension(spec, relPosix)
      ) {
        violations.push({
          rule: "no-static-extension-import",
          file: relPosix,
          line: lineNumberAt(source, stmt.start ?? 0),
          detail: spec,
        });
      }

      if (
        enabledRules.has("no-extension-process-or-core-import") &&
        isExtensionPath(relPosix) &&
        specifierForbiddenInExtension(spec, relPosix)
      ) {
        violations.push({
          rule: "no-extension-process-or-core-import",
          file: relPosix,
          line: lineNumberAt(source, stmt.start ?? 0),
          detail: spec,
        });
      }

      if (stmt.type !== "ImportDeclaration" || stmt.importKind === "type") continue;

      if (PROCESS_MODULE_SPECIFIER_RE.test(spec)) {
        const isChildProcess = /^(?:node:)?child_process$/.test(spec);
        for (const item of stmt.specifiers ?? []) {
          if (item.type === "ImportNamespaceSpecifier") {
            cpNamespaces.add(item.local.name);
          } else if (item.type === "ImportDefaultSpecifier") {
            if (isChildProcess) cpNamespaces.add(item.local.name);
            else cpCallables.set(item.local.name, spec);
          } else if (item.type === "ImportSpecifier" && item.importKind !== "type") {
            const imported =
              item.imported.type === "Identifier"
                ? item.imported.name
                : String(item.imported.value);
            if (CP_EXEC_FNS.has(imported)) {
              cpCallables.set(item.local.name, imported);
            }
          }
        }
      }

      if (FS_MODULE_SPECIFIER_RE.test(spec)) {
        for (const item of stmt.specifiers ?? []) {
          if (item.type === "ImportDefaultSpecifier" || item.type === "ImportNamespaceSpecifier") {
            fsNamespaces.add(item.local.name);
          } else if (item.type === "ImportSpecifier" && item.importKind !== "type") {
            const imported =
              item.imported.type === "Identifier"
                ? item.imported.name
                : String(item.imported.value);
            if (imported === "promises") {
              fsNamespaces.add(item.local.name);
            } else if (FS_WRITE_FNS.has(imported)) {
              fsCallables.set(item.local.name, imported);
            }
          }
        }
      }
    }
  }

  function resolveCpRef(rawExpr) {
    const expr = unwrapExpr(rawExpr);
    if (!expr) return null;
    if (expr.type === "Identifier") {
      return cpCallables.get(expr.name) ?? null;
    }
    if (expr.type === "MemberExpression") {
      const prop = memberPropertyName(expr);
      if (prop === "call" || prop === "apply" || prop === "bind") {
        return resolveCpRef(expr.object);
      }
      if (!prop || !CP_EXEC_FNS.has(prop)) return null;
      const obj = unwrapExpr(expr.object);
      if (obj?.type === "Identifier" && cpNamespaces.has(obj.name)) {
        return `${obj.name}.${prop}`;
      }
      const inlineSpec = extractModuleLoadSpecifier(obj, constBindings, requireNames);
      if (inlineSpec && PROCESS_MODULE_SPECIFIER_RE.test(inlineSpec)) {
        return `child_process.${prop}`;
      }
    }
    return null;
  }

  function resolveFsWriteRef(rawExpr) {
    const expr = unwrapExpr(rawExpr);
    if (!expr) return null;
    if (expr.type === "Identifier") {
      return fsCallables.get(expr.name) ?? null;
    }
    if (expr.type === "MemberExpression") {
      const prop = memberPropertyName(expr);
      if (prop === "call" || prop === "apply" || prop === "bind") {
        return resolveFsWriteRef(expr.object);
      }
      if (!prop || !FS_WRITE_FNS.has(prop)) return null;
      const obj = unwrapExpr(expr.object);
      if (obj?.type === "Identifier" && fsNamespaces.has(obj.name)) {
        return `${obj.name}.${prop}`;
      }
      if (obj?.type === "MemberExpression" && memberPropertyName(obj) === "promises") {
        const rootObj = unwrapExpr(obj.object);
        if (rootObj?.type === "Identifier" && fsNamespaces.has(rootObj.name)) {
          return `${rootObj.name}.promises.${prop}`;
        }
      }
      const inlineSpec = extractModuleLoadSpecifier(obj, constBindings, requireNames);
      if (inlineSpec && FS_MODULE_SPECIFIER_RE.test(inlineSpec)) {
        return `fs.${prop}`;
      }
    }
    return null;
  }

  walkEstree(ast.program, (node) => {
    if (node.type === "VariableDeclarator" && node.init) {
      if (node.id?.type === "Identifier") {
        constBindings.set(node.id.name, node.init);
      }
      const loadedSpec = extractModuleLoadSpecifier(node.init, constBindings, requireNames);
      if (loadedSpec) {
        registerPatternBindings(
          node.id,
          loadedSpec,
          cpCallables,
          cpNamespaces,
          fsCallables,
          fsNamespaces,
        );
      } else if (node.id?.type === "ObjectPattern") {
        const init = unwrapExpr(node.init);
        if (init?.type === "Identifier") {
          if (cpNamespaces.has(init.name)) {
            registerPatternBindings(
              node.id,
              "node:child_process",
              cpCallables,
              cpNamespaces,
              fsCallables,
              fsNamespaces,
            );
          }
          if (fsNamespaces.has(init.name)) {
            registerPatternBindings(
              node.id,
              "node:fs",
              cpCallables,
              cpNamespaces,
              fsCallables,
              fsNamespaces,
            );
          }
        } else if (init?.type === "MemberExpression" && memberPropertyName(init) === "promises") {
          const rootObj = unwrapExpr(init.object);
          if (rootObj?.type === "Identifier" && fsNamespaces.has(rootObj.name)) {
            registerPatternBindings(
              node.id,
              "node:fs/promises",
              cpCallables,
              cpNamespaces,
              fsCallables,
              fsNamespaces,
            );
          }
        }
      } else if (node.id?.type === "Identifier") {
        const init = unwrapExpr(node.init);
        const cpAlias = resolveCpRef(init);
        if (cpAlias) cpCallables.set(node.id.name, cpAlias);
        const fsAlias = resolveFsWriteRef(init);
        if (fsAlias) fsCallables.set(node.id.name, fsAlias);
        if (init?.type === "MemberExpression" && memberPropertyName(init) === "promises") {
          const rootObj = unwrapExpr(init.object);
          if (rootObj?.type === "Identifier" && fsNamespaces.has(rootObj.name)) {
            fsNamespaces.add(node.id.name);
          }
        }
        if (init?.type === "CallExpression") {
          const callee = unwrapExpr(init.callee);
          const isPromisify =
            (callee?.type === "Identifier" && callee.name === "promisify") ||
            (callee?.type === "MemberExpression" && memberPropertyName(callee) === "promisify");
          if (isPromisify && init.arguments?.[0]) {
            const wrapped = resolveCpRef(init.arguments[0]);
            if (wrapped) cpCallables.set(node.id.name, wrapped);
          }
        }
      }
    }

    if (
      node.type === "CallExpression" &&
      node.callee?.type === "MemberExpression" &&
      memberPropertyName(node.callee) === "then"
    ) {
      const loadedSpec = extractModuleLoadSpecifier(
        node.callee.object,
        constBindings,
        requireNames,
      );
      const cb = unwrapExpr(node.arguments?.[0]);
      if (
        loadedSpec &&
        (cb?.type === "ArrowFunctionExpression" || cb?.type === "FunctionExpression") &&
        cb.params?.[0]
      ) {
        registerPatternBindings(
          cb.params[0],
          loadedSpec,
          cpCallables,
          cpNamespaces,
          fsCallables,
          fsNamespaces,
        );
      }
    }

    if (
      enabledRules.has("no-direct-af-import-in-bots") &&
      isBotsPath(relPosix) &&
      !isAfDelegationBotsPath(relPosix)
    ) {
      const dynamicTarget =
        node.type === "ImportExpression"
          ? node.source
          : node.type === "CallExpression" &&
              unwrapExpr(node.callee)?.type === "Identifier" &&
              requireNames.has(unwrapExpr(node.callee).name)
            ? node.arguments?.[0]
            : null;
      if (dynamicTarget) {
        const fragments = [];
        collectStringFragments(dynamicTarget, constBindings, fragments);
        const hit = fragments.find((f) => specifierTargetsAfModule(f, relPosix));
        if (hit) {
          violations.push({
            rule: "no-direct-af-import-in-bots",
            file: relPosix,
            line: lineNumberAt(source, node.start ?? 0),
            detail: hit,
          });
        }
      }
    }

    if (
      (enabledRules.has("no-static-extension-import") && !isExtensionPath(relPosix)) ||
      (enabledRules.has("no-extension-process-or-core-import") && isExtensionPath(relPosix))
    ) {
      const dynamicTarget =
        node.type === "ImportExpression"
          ? node.source
          : node.type === "CallExpression" &&
              unwrapExpr(node.callee)?.type === "Identifier" &&
              requireNames.has(unwrapExpr(node.callee).name)
            ? node.arguments?.[0]
            : null;
      if (dynamicTarget) {
        const fragments = [];
        collectStringFragments(dynamicTarget, constBindings, fragments);
        if (enabledRules.has("no-static-extension-import") && !isExtensionPath(relPosix)) {
          const hit = fragments.find((f) => specifierTargetsBuiltinExtension(f, relPosix));
          if (hit) {
            violations.push({
              rule: "no-static-extension-import",
              file: relPosix,
              line: lineNumberAt(source, node.start ?? 0),
              detail: hit,
            });
          }
        }
        if (enabledRules.has("no-extension-process-or-core-import") && isExtensionPath(relPosix)) {
          const hit = fragments.find((f) => specifierForbiddenInExtension(f, relPosix));
          if (hit) {
            violations.push({
              rule: "no-extension-process-or-core-import",
              file: relPosix,
              line: lineNumberAt(source, node.start ?? 0),
              detail: hit,
            });
          }
        }
      }
    }
  });

  walkEstree(ast.program, (node) => {
    if (
      node.type === "TaggedTemplateExpression" &&
      enabledRules.has("no-af-spawn-outside-bridge") &&
      !AF_SPAWN_ALLOWLIST.has(relPosix)
    ) {
      const cpTag = resolveCpRef(node.tag);
      if (cpTag) {
        const fragments = [];
        collectStringFragments(node.quasi, constBindings, fragments);
        if (fragments.some((f) => fragmentInvokesAfBinary(f))) {
          violations.push({
            rule: "no-af-spawn-outside-bridge",
            file: relPosix,
            line: lineNumberAt(source, node.start ?? 0),
            detail: `${cpTag}\`...\``,
          });
        }
      }
      return;
    }

    if (node.type !== "CallExpression") return;

    if (enabledRules.has("no-af-spawn-outside-bridge") && !AF_SPAWN_ALLOWLIST.has(relPosix)) {
      const cpCall = resolveCpRef(node.callee);
      if (cpCall) {
        const callee = unwrapExpr(node.callee);
        const isCallOrApply =
          callee?.type === "MemberExpression" &&
          (memberPropertyName(callee) === "call" ||
            memberPropertyName(callee) === "apply" ||
            memberPropertyName(callee) === "bind");
        const argSlice = isCallOrApply
          ? (node.arguments ?? []).slice(1, 3)
          : (node.arguments ?? []).slice(0, 2);
        const fragments = [];
        for (const arg of argSlice) {
          collectStringFragments(arg, constBindings, fragments);
        }
        if (fragments.some((f) => fragmentInvokesAfBinary(f))) {
          violations.push({
            rule: "no-af-spawn-outside-bridge",
            file: relPosix,
            line: lineNumberAt(source, node.start ?? 0),
            detail: cpCall,
          });
        }
      }
    }

    if (enabledRules.has("no-agent-flow-write")) {
      const fsWrite = resolveFsWriteRef(node.callee);
      if (fsWrite) {
        const baseFn = fsWrite.split(".").pop() ?? fsWrite;
        if (
          (baseFn === "open" || baseFn === "openSync") &&
          isReadOnlyOpenMode(node, constBindings)
        ) {
          return;
        }
        const callee = unwrapExpr(node.callee);
        const isCallOrApply =
          callee?.type === "MemberExpression" &&
          (memberPropertyName(callee) === "call" ||
            memberPropertyName(callee) === "apply" ||
            memberPropertyName(callee) === "bind");
        const rawArgs = isCallOrApply ? (node.arguments ?? []).slice(1) : (node.arguments ?? []);
        const twoPathFns = new Set([
          "rename",
          "renameSync",
          "cp",
          "cpSync",
          "copyFile",
          "copyFileSync",
          "symlink",
          "symlinkSync",
          "link",
          "linkSync",
        ]);
        const pathArgs = twoPathFns.has(baseFn) ? rawArgs.slice(0, 2) : rawArgs.slice(0, 1);
        const fragments = [];
        for (const arg of pathArgs) {
          collectStringFragments(arg, constBindings, fragments);
        }
        if (fragmentsReferenceAfLedger(fragments, relPosix)) {
          violations.push({
            rule: "no-agent-flow-write",
            file: relPosix,
            line: lineNumberAt(source, node.start ?? 0),
            detail: fsWrite,
          });
        }
      }
    }
  });

  return violations;
}

export function scanSingleCore(rootDir, opts = {}) {
  const files = collectScopedSourceFiles(rootDir);
  const violations = [];
  for (const { fullPath, relPosix } of files) {
    const raw = readFileSync(fullPath, "utf8");
    violations.push(...scanSourceForSingleCore(raw, relPosix, opts));
  }
  return { filesScanned: files.length, violations };
}

function parseCliArgs(argv) {
  const rootIdx = argv.indexOf("--root");
  const rootDir =
    rootIdx !== -1 && argv[rootIdx + 1]
      ? resolve(argv[rootIdx + 1])
      : fileURLToPath(new URL("..", import.meta.url));
  return { rootDir };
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
  const { rootDir } = parseCliArgs(process.argv.slice(2));
  if (!statSync(rootDir).isDirectory()) {
    console.error(`lint-single-core: target is not a directory: ${rootDir}`);
    process.exit(1);
  }
  const result = scanSingleCore(rootDir);
  if (result.violations.length > 0) {
    for (const v of result.violations) {
      console.error(
        `[${v.rule}] ${v.file}:${v.line} forbidden single-core violation (${v.detail})`,
      );
    }
    process.exit(1);
  }
  console.log(`lint-single-core: OK (${result.filesScanned} files scanned, 0 violations)`);
}
