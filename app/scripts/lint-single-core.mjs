import { readdirSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, extname, join, posix, relative, resolve } from "node:path";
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
]);

const AF_SPAWN_ALLOWLIST = new Set([
  "apps/server/src/af/control-bridge.ts",
  "apps/server/src/af/invoke.ts",
  "scripts/lint-af-boundaries.mjs",
  "scripts/lint-single-core.mjs",
]);

const SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".git",
  ".turbo",
  "drizzle",
  "test",
  "tests",
  "e2e",
  "fixtures",
  "__tests__",
]);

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

const SHELL_PREFIX_WORDS = new Set(["exec", "command", "env", "nohup", "time", "nice", "sudo"]);

function shouldCheckFile(relPosix) {
  if (
    relPosix.endsWith(".d.ts") ||
    relPosix.endsWith(".d.mts") ||
    relPosix.includes(".test.") ||
    relPosix.includes(".spec.")
  ) {
    return false;
  }
  if (!relPosix.startsWith("apps/")) return false;
  return CHECKED_EXTENSIONS.has(extname(relPosix));
}

function collectAppSourceFiles(rootDir, currentDir = rootDir, out = []) {
  for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
    const fullPath = join(currentDir, entry.name);
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(entry.name)) {
        collectAppSourceFiles(rootDir, fullPath, out);
      }
      continue;
    }
    if (!entry.isFile()) continue;
    const relPosix = relative(rootDir, fullPath).replaceAll("\\", "/");
    if (shouldCheckFile(relPosix)) {
      out.push({ fullPath, relPosix });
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

function collectStringFragments(rawNode, constBindings, out, depth = 0) {
  if (!rawNode || depth > 5) return;
  const node = unwrapExpr(rawNode);
  if (!node) return;
  if (node.type === "Literal" && typeof node.value === "string") {
    out.push(node.value);
    return;
  }
  if (node.type === "TemplateLiteral") {
    for (const quasi of node.quasis ?? []) {
      const text = quasi.value?.cooked ?? quasi.value?.raw ?? "";
      if (text) out.push(text);
    }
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
  if (node.type === "ArrayExpression") {
    for (const elem of node.elements ?? []) {
      collectStringFragments(elem, constBindings, out, depth + 1);
    }
    return;
  }
  if (node.type === "CallExpression") {
    for (const arg of node.arguments ?? []) {
      collectStringFragments(arg, constBindings, out, depth + 1);
    }
  }
}

function fragmentsReferenceAfLedger(fragments) {
  for (const raw of fragments) {
    const normalized = raw.trim().toLowerCase();
    if (!normalized) continue;
    if (AF_LEDGER_EXACT_TOKENS.has(normalized)) return true;
    if (AF_LEDGER_FRAGMENT_RE.test(normalized)) return true;
  }
  return false;
}

function fragmentInvokesAfBinary(raw, depth = 0) {
  if (depth > 4) return false;
  const trimmed = raw.trim();
  if (!trimmed) return false;
  if (trimmed === "af" || trimmed === "afx") return true;
  if (/(?:^|[\\/])afx?$/.test(trimmed)) return true;

  const dashCRe = /(?:^|\s)-[A-Za-z]*c\s+("([^"\\]|\\.)*"|'([^'\\]|\\.)*')/g;
  for (const match of trimmed.matchAll(dashCRe)) {
    const quoted = match[1] ?? "";
    const inner = quoted.length >= 2 ? quoted.slice(1, -1) : quoted;
    if (fragmentInvokesAfBinary(inner, depth + 1)) return true;
  }

  const segments = trimmed.split(/(?:&&|\|\||[;|\n\r`()]|\$\()/);
  for (const seg of segments) {
    const words = seg.trim().split(/\s+/).filter(Boolean);
    for (const word of words) {
      const clean = word.replace(/^["']|["']$/g, "");
      if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(clean)) continue;
      const base = clean.split(/[\\/]/).pop() ?? "";
      if (SHELL_PREFIX_WORDS.has(base)) continue;
      if (base === "af" || base === "afx") return true;
      break;
    }
  }
  return false;
}

function isReadOnlyOpenMode(callNode) {
  const modeArg = unwrapExpr(callNode.arguments?.[1]);
  if (!modeArg) return false;
  if (modeArg.type === "Literal" && typeof modeArg.value === "string") {
    return modeArg.value === "r";
  }
  if (
    modeArg.type === "TemplateLiteral" &&
    modeArg.expressions.length === 0 &&
    modeArg.quasis.length === 1
  ) {
    return (modeArg.quasis[0]?.value?.cooked ?? "") === "r";
  }
  return false;
}

function extractStaticString(rawNode) {
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (
    node.type === "TemplateLiteral" &&
    node.expressions.length === 0 &&
    node.quasis.length === 1
  ) {
    return node.quasis[0]?.value?.cooked ?? null;
  }
  return null;
}

function extractModuleLoadSpecifier(rawNode) {
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "AwaitExpression") {
    return extractModuleLoadSpecifier(node.argument);
  }
  if (node.type === "ImportExpression") {
    return extractStaticString(node.source);
  }
  if (
    node.type === "CallExpression" &&
    node.callee?.type === "Identifier" &&
    node.callee.name === "require"
  ) {
    return extractStaticString(node.arguments?.[0]);
  }
  return null;
}

function registerDestructuredBindings(pattern, spec, cpCallables, fsCallables) {
  if (pattern?.type !== "ObjectPattern") return;
  for (const prop of pattern.properties ?? []) {
    if (prop.type !== "Property") continue;
    const keyName =
      prop.key?.type === "Identifier"
        ? prop.key.name
        : prop.key?.type === "Literal" && typeof prop.key.value === "string"
          ? prop.key.value
          : null;
    const localName = prop.value?.type === "Identifier" ? prop.value.name : null;
    if (!keyName || !localName) continue;
    if (PROCESS_MODULE_SPECIFIER_RE.test(spec) && CP_EXEC_FNS.has(keyName)) {
      cpCallables.set(localName, keyName);
    }
    if (FS_MODULE_SPECIFIER_RE.test(spec) && FS_WRITE_FNS.has(keyName)) {
      fsCallables.set(localName, keyName);
    }
  }
}

function isBotsPath(relPosix) {
  return /(?:^|\/)bots\//.test(relPosix);
}

function isAfDelegationBotsPath(relPosix) {
  return /(?:^|\/)bots\/af-delegation\//.test(relPosix);
}

function specifierTargetsAfModule(specifier, relPosix) {
  if (typeof specifier !== "string") return false;
  const trimmed = specifier.trim();
  if (trimmed === "@codeden/server/af-bootstrap") return true;
  if (/(?:^|\/)af(?:\/|$)/.test(trimmed) && !trimmed.startsWith(".")) {
    return trimmed.startsWith("@codeden/server/af");
  }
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
            if (FS_WRITE_FNS.has(imported)) {
              fsCallables.set(item.local.name, imported);
            }
          }
        }
      }
    }
  }

  walkEstree(ast.program, (node) => {
    if (node.type === "VariableDeclarator" && node.init) {
      const loadedSpec = extractModuleLoadSpecifier(node.init);
      if (node.id?.type === "Identifier") {
        constBindings.set(node.id.name, node.init);
        if (loadedSpec) {
          if (PROCESS_MODULE_SPECIFIER_RE.test(loadedSpec)) {
            if (/^(?:node:)?child_process$/.test(loadedSpec)) cpNamespaces.add(node.id.name);
            else cpCallables.set(node.id.name, loadedSpec);
          }
          if (FS_MODULE_SPECIFIER_RE.test(loadedSpec)) fsNamespaces.add(node.id.name);
        }
        const init = unwrapExpr(node.init);
        if (init?.type === "CallExpression") {
          const callee = unwrapExpr(init.callee);
          const isPromisify =
            (callee?.type === "Identifier" && callee.name === "promisify") ||
            (callee?.type === "MemberExpression" && memberPropertyName(callee) === "promisify");
          if (isPromisify && init.arguments?.[0]) {
            const wrapped = resolveCpCallName(init.arguments[0]);
            if (wrapped) cpCallables.set(node.id.name, wrapped);
          }
        }
      } else if (node.id?.type === "ObjectPattern" && loadedSpec) {
        registerDestructuredBindings(node.id, loadedSpec, cpCallables, fsCallables);
      }
    }

    if (
      enabledRules.has("no-direct-af-import-in-bots") &&
      isBotsPath(relPosix) &&
      !isAfDelegationBotsPath(relPosix)
    ) {
      const dynamicSpec =
        node.type === "ImportExpression"
          ? extractStaticString(node.source)
          : node.type === "CallExpression" &&
              node.callee?.type === "Identifier" &&
              node.callee.name === "require"
            ? extractStaticString(node.arguments?.[0])
            : null;
      if (dynamicSpec && specifierTargetsAfModule(dynamicSpec, relPosix)) {
        violations.push({
          rule: "no-direct-af-import-in-bots",
          file: relPosix,
          line: lineNumberAt(source, node.start ?? 0),
          detail: dynamicSpec,
        });
      }
    }
  });

  function resolveCpCallName(rawCallee) {
    const callee = unwrapExpr(rawCallee);
    if (!callee) return null;
    if (callee.type === "Identifier") {
      return cpCallables.get(callee.name) ?? null;
    }
    if (callee.type === "MemberExpression") {
      const prop = memberPropertyName(callee);
      if (!prop || !CP_EXEC_FNS.has(prop)) return null;
      const obj = unwrapExpr(callee.object);
      if (obj?.type === "Identifier" && cpNamespaces.has(obj.name)) {
        return `${obj.name}.${prop}`;
      }
      if (
        obj?.type === "CallExpression" &&
        obj.callee?.type === "Identifier" &&
        obj.callee.name === "require" &&
        obj.arguments?.[0]?.type === "Literal" &&
        typeof obj.arguments[0].value === "string" &&
        PROCESS_MODULE_SPECIFIER_RE.test(obj.arguments[0].value)
      ) {
        return `child_process.${prop}`;
      }
    }
    return null;
  }

  function resolveFsWriteName(rawCallee) {
    const callee = unwrapExpr(rawCallee);
    if (!callee) return null;
    if (callee.type === "Identifier") {
      return fsCallables.get(callee.name) ?? null;
    }
    if (callee.type === "MemberExpression") {
      const prop = memberPropertyName(callee);
      if (!prop || !FS_WRITE_FNS.has(prop)) return null;
      const obj = unwrapExpr(callee.object);
      if (obj?.type === "Identifier" && fsNamespaces.has(obj.name)) {
        return `${obj.name}.${prop}`;
      }
      if (obj?.type === "MemberExpression" && memberPropertyName(obj) === "promises") {
        const rootObj = unwrapExpr(obj.object);
        if (rootObj?.type === "Identifier" && fsNamespaces.has(rootObj.name)) {
          return `${rootObj.name}.promises.${prop}`;
        }
      }
    }
    return null;
  }

  walkEstree(ast.program, (node) => {
    if (node.type !== "CallExpression") return;

    if (enabledRules.has("no-af-spawn-outside-bridge") && !AF_SPAWN_ALLOWLIST.has(relPosix)) {
      const cpCall = resolveCpCallName(node.callee);
      if (cpCall) {
        const fragments = [];
        for (const arg of (node.arguments ?? []).slice(0, 2)) {
          collectStringFragments(arg, constBindings, fragments);
        }
        if (fragments.some(fragmentInvokesAfBinary)) {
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
      const fsWrite = resolveFsWriteName(node.callee);
      if (fsWrite) {
        const baseFn = fsWrite.split(".").pop() ?? fsWrite;
        if ((baseFn === "open" || baseFn === "openSync") && isReadOnlyOpenMode(node)) return;
        const pathArgs =
          baseFn === "rename" ||
          baseFn === "renameSync" ||
          baseFn === "cp" ||
          baseFn === "cpSync" ||
          baseFn === "copyFile" ||
          baseFn === "copyFileSync"
            ? (node.arguments ?? []).slice(0, 2)
            : (node.arguments ?? []).slice(0, 1);
        const fragments = [];
        for (const arg of pathArgs) {
          collectStringFragments(arg, constBindings, fragments);
        }
        if (fragmentsReferenceAfLedger(fragments)) {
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
  const files = collectAppSourceFiles(rootDir);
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
