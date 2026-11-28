import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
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
    throw new Error("lint-af-boundaries: rolldown/experimental parseSync unavailable");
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

const ALLOWED_FILES = new Set(["apps/server/src/af/invoke.ts", "scripts/lint-af-boundaries.mjs"]);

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

const TEST_WALK_SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".git",
  ".turbo",
  "drizzle",
  "fixtures",
]);

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".mjs", ".js", ".cjs"]);

const PROCESS_MODULE_SPECIFIER_RE = /^(?:node:)?child_process$|^cross-spawn$|^execa(?:\/.*)?$/;
const FS_MODULE_SPECIFIER_RE = /^(?:node:)?fs(?:\/promises)?$/;

const NODE_CP_FNS = new Set([
  "spawn",
  "spawnSync",
  "exec",
  "execSync",
  "execFile",
  "execFileSync",
  "fork",
]);

const NODE_CP_NO_EXEC = new Set([
  "spawn",
  "spawnSync",
  "execSync",
  "execFile",
  "execFileSync",
  "fork",
]);

const KNOWN_HELPERS = new Set([
  "spawnResolved",
  "runCommand",
  "runTool",
  "runShell",
  "resolveExecutable",
  "resolveTool",
  "findExecutable",
  "quickLocate",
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
  "open",
  "openSync",
  "createWriteStream",
]);

const AF_LEDGER_EXACT_TOKENS = new Set([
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

const QA_BOUNDARY_PREFIXES = ["apps/server/src/qa/", "apps/server/src/qa-evidence/"];
const AF_SERVER_SRC_PREFIX = "apps/server/src/af/";
const QA_ALLOWED_AF_SUBPATHS = new Set([
  "projection-db",
  "projection-git",
  "projection-snapshot",
  "projection-sqlite",
  "projection-store",
  "projection-types",
  "projection-validate",
]);
const STRIP_MODULE_EXT_RE = /\.(?:[cm]?ts|[cm]?js|tsx|jsx)$/i;

const TEST_ROOT_NAMES = new Set(["it", "test", "describe", "suite", "context", "specify"]);
const FOCUSED_TEST_IDENTIFIERS = new Set(["fit", "fdescribe"]);
const SKIPPED_TEST_IDENTIFIERS = new Set(["xit", "xdescribe", "xtest"]);

const NON_CALL_KEYWORDS = new Set([
  "if",
  "for",
  "while",
  "switch",
  "catch",
  "return",
  "throw",
  "typeof",
  "await",
  "yield",
  "new",
  "import",
  "require",
  "function",
  "class",
]);

const EXACT_AF_LITERAL_RE = /["'`]afx?["'`]/;
const AF_PATH_LITERAL_RE = /["'`][^"'`\n]*[\\/]afx?["'`]/;
const LOCKED_AF_ARG_RE =
  /\b(?:afPath|afExe|afBin|afCommand|lockedAf)\b|\.af\.path\b|resolveLockedAfPath|readLockedAfPath/;
const STRING_LITERAL_RE = /"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`/g;

const SHELL_PREFIX_WORDS = new Set(["exec", "command", "env", "nohup", "time", "nice", "sudo"]);

const COMMENT_ISSUE_REF_RE = /#\d+|\b(?:RFC|ADR|SPEC)[-\s]?\d+|https?:\/\/|§\d+/i;
const COMMENT_BANNER_RE = /^(?:[-=*#~_]{4,}.*|.*[-=*#~_]{4,})$/;
const COMMENT_TODO_RE = /\b(?:TODO|FIXME|HACK|XXX)\b/i;
const COMMENT_EXCUSE_RE =
  /\b(?:do not remove|don't remove|too risky|fine for now|temporary hack|quick hack|workaround for our)\b/i;
const COMMENT_NARRATING_RE =
  /^(?:increment|decrement|return (?:the )?(?:result|value)|set (?:the )?\w+ to|initialize (?:the )?\w+|loop (?:over|through)|check if|import |helper function|end of )/i;
const COMMENT_CODE_RE =
  /^(?:const|let|var|return|import|export|function|class|if|for|while|switch|try|catch|await)\b.*(?:[=({;]|=>)/;

function shouldCheckFile(relPosix) {
  if (ALLOWED_FILES.has(relPosix)) return false;
  if (
    relPosix.endsWith(".d.ts") ||
    relPosix.endsWith(".d.mts") ||
    relPosix.includes(".test.") ||
    relPosix.includes(".spec.")
  ) {
    return false;
  }
  return CHECKED_EXTENSIONS.has(extname(relPosix));
}

function shouldCheckTestFile(relPosix) {
  if (relPosix.endsWith(".d.ts") || relPosix.endsWith(".d.mts")) return false;
  if (!CHECKED_EXTENSIONS.has(extname(relPosix))) return false;
  return relPosix.includes(".test.") || relPosix.includes(".spec.");
}

function isAfOwnedCommentChecked(relPosix) {
  if (relPosix.startsWith("apps/server/src/af/")) return true;
  if (relPosix === "apps/server/src/routes/body-limit.ts") return true;
  if (relPosix === "scripts/desk-metrics.mjs") return true;
  if (relPosix === "scripts/lint-af-boundaries.mjs") return true;
  return false;
}

function collectSourceFiles(rootDir, currentDir = rootDir, out = []) {
  for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
    const fullPath = join(currentDir, entry.name);
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(entry.name)) {
        collectSourceFiles(rootDir, fullPath, out);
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

function collectTestFiles(rootDir, currentDir = rootDir, out = []) {
  for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
    const fullPath = join(currentDir, entry.name);
    if (entry.isDirectory()) {
      if (!TEST_WALK_SKIP_DIRS.has(entry.name)) {
        collectTestFiles(rootDir, fullPath, out);
      }
      continue;
    }
    if (!entry.isFile()) continue;
    const relPosix = relative(rootDir, fullPath).replaceAll("\\", "/");
    if (shouldCheckTestFile(relPosix)) {
      out.push({ fullPath, relPosix });
    }
  }
  return out;
}

function canStartRegex(prevNonSpace) {
  if (!prevNonSpace) return true;
  return "=([{,;:!&|?{}\n+-*%~^<>".includes(prevNonSpace);
}

function stripCommentsPreservingStrings(source) {
  let out = "";
  let i = 0;
  let prevNonSpace = "";
  const n = source.length;

  while (i < n) {
    const ch = source[i];
    const next = source[i + 1];

    if (ch === "'" || ch === '"' || ch === "`") {
      const quote = ch;
      out += ch;
      i += 1;
      while (i < n) {
        const c = source[i];
        out += c;
        if (c === "\\") {
          if (i + 1 < n) {
            out += source[i + 1];
            i += 2;
            continue;
          }
        }
        i += 1;
        if (c === quote) break;
      }
      prevNonSpace = quote;
      continue;
    }

    if (ch === "/" && next === "/") {
      out += "  ";
      i += 2;
      while (i < n && source[i] !== "\n") {
        out += " ";
        i += 1;
      }
      continue;
    }

    if (ch === "/" && next === "*") {
      out += "  ";
      i += 2;
      while (i < n && !(source[i] === "*" && source[i + 1] === "/")) {
        out += source[i] === "\n" ? "\n" : " ";
        i += 1;
      }
      if (i < n) {
        out += "  ";
        i += 2;
      }
      continue;
    }

    if (ch === "/" && canStartRegex(prevNonSpace)) {
      out += ch;
      i += 1;
      let inClass = false;
      while (i < n) {
        const c = source[i];
        out += c;
        if (c === "\\") {
          if (i + 1 < n) {
            out += source[i + 1];
            i += 2;
            continue;
          }
        }
        if (c === "[") inClass = true;
        else if (c === "]") inClass = false;
        else if (c === "/" && !inClass) {
          i += 1;
          break;
        }
        if (c === "\n") {
          i += 1;
          break;
        }
        i += 1;
      }
      prevNonSpace = "/";
      continue;
    }

    out += ch;
    if (ch !== " " && ch !== "\t" && ch !== "\r") {
      prevNonSpace = ch;
    }
    i += 1;
  }

  return out;
}

function collectTrackedBindings(stripped) {
  const callables = new Set();
  const namespaces = new Set();

  const importRe =
    /(?:^|[;\n])\s*import\b(?!\s*["'])((?:(?!\bimport\b)[^;])*?)\bfrom\s*(["'])([^"']+)\2/g;
  for (const match of stripped.matchAll(importRe)) {
    const clause = match[1]?.trim() ?? "";
    const spec = match[3] ?? "";
    if (!PROCESS_MODULE_SPECIFIER_RE.test(spec)) continue;
    if (/^type(?:\s+|\s*\{)/.test(clause)) continue;

    const isChildProcess = /^(?:node:)?child_process$/.test(spec);
    const nsMatch = /\*\s+as\s+([A-Za-z_$][\w$]*)/.exec(clause);
    if (nsMatch?.[1]) {
      namespaces.add(nsMatch[1]);
    }

    const defaultMatch = /^([A-Za-z_$][\w$]*)(?:\s*,|$)/.exec(clause);
    if (defaultMatch?.[1] && defaultMatch[1] !== "type") {
      if (isChildProcess) namespaces.add(defaultMatch[1]);
      else callables.add(defaultMatch[1]);
    }

    const namedMatch = /\{([\s\S]*?)\}/.exec(clause);
    if (namedMatch?.[1]) {
      for (const item of namedMatch[1].split(",")) {
        const trimmed = item.trim();
        if (!trimmed || /^type\s+/.test(trimmed)) continue;
        const parts = trimmed.split(/\s+as\s+/);
        const local = (parts[1] ?? parts[0] ?? "").trim();
        if (/^[A-Za-z_$][\w$]*$/.test(local)) {
          callables.add(local);
        }
      }
    }
  }

  const reqNsRe =
    /\b(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:await\s+)?(?:require|import)\s*\(\s*(["'])([^"']+)\2\s*\)/g;
  for (const match of stripped.matchAll(reqNsRe)) {
    const name = match[1];
    const spec = match[3] ?? "";
    if (!name || !PROCESS_MODULE_SPECIFIER_RE.test(spec)) continue;
    if (/^(?:node:)?child_process$/.test(spec)) namespaces.add(name);
    else callables.add(name);
  }

  const reqDestructRe =
    /\b(?:const|let|var)\s*\{([\s\S]*?)\}\s*=\s*(?:await\s+)?(?:require|import)\s*\(\s*(["'])([^"']+)\2\s*\)/g;
  for (const match of stripped.matchAll(reqDestructRe)) {
    const body = match[1] ?? "";
    const spec = match[3] ?? "";
    if (!PROCESS_MODULE_SPECIFIER_RE.test(spec)) continue;
    for (const item of body.split(",")) {
      const trimmed = item.trim();
      if (!trimmed) continue;
      const parts = trimmed.split(/\s*:\s*/);
      const local = (parts[1] ?? parts[0] ?? "").trim();
      if (/^[A-Za-z_$][\w$]*$/.test(local)) {
        callables.add(local);
      }
    }
  }

  const promisifyRe =
    /\b(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:[\w$]+\.)?promisify\s*\(\s*([A-Za-z_$][\w$.]*)\s*\)/g;
  for (const match of stripped.matchAll(promisifyRe)) {
    const local = match[1];
    const target = match[2] ?? "";
    if (!local || !target) continue;
    const dotParts = target.split(".");
    const head = dotParts[0] ?? "";
    const tail = dotParts[dotParts.length - 1] ?? "";
    if (
      callables.has(target) ||
      KNOWN_HELPERS.has(target) ||
      NODE_CP_FNS.has(target) ||
      (dotParts.length === 2 && namespaces.has(head) && NODE_CP_FNS.has(tail))
    ) {
      callables.add(local);
    }
  }

  const taintedVars = new Set();
  const taintAssignRe =
    /(?<![.\w$])([A-Za-z_$][\w$]*)\s*(?::[^=;{}]{1,80})?=(?![=>])(?:[^;={}]|\{[^{};=]*\}){0,400}?(?:\b(?:resolveLockedAfPath|readLockedAfPath)\s*\(|\.af\.path\b)/g;
  for (const match of stripped.matchAll(taintAssignRe)) {
    if (match[1]) taintedVars.add(match[1]);
  }

  const taintDestructureRe =
    /\b(?:const|let|var)\s*\{[^;]*?\baf\s*:\s*\{[^;]*?\bpath\s*(?::\s*([A-Za-z_$][\w$]*))?[^;]*?\}[^;]*?\}\s*=/g;
  for (const match of stripped.matchAll(taintDestructureRe)) {
    taintedVars.add(match[1] ?? "path");
  }

  const taintAfEntryRe =
    /\b(?:const|let|var)\s*\{[^}]*?\bpath\s*(?::\s*([A-Za-z_$][\w$]*))?[^}]*\}\s*=\s*[\w$.]*\.af\b(?![\w$])/g;
  for (const match of stripped.matchAll(taintAfEntryRe)) {
    taintedVars.add(match[1] ?? "path");
  }

  return { callables, namespaces, taintedVars };
}

function extractCallArguments(text, openParenIndex) {
  let depth = 0;
  let i = openParenIndex;
  const n = text.length;

  while (i < n) {
    const ch = text[i];
    if (ch === "'" || ch === '"' || ch === "`") {
      const quote = ch;
      i += 1;
      while (i < n) {
        if (text[i] === "\\") {
          i += 2;
          continue;
        }
        if (text[i] === quote) {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    if (ch === "(") depth += 1;
    else if (ch === ")") {
      depth -= 1;
      if (depth === 0) {
        return text.slice(openParenIndex + 1, i);
      }
    }
    i += 1;
  }

  return text.slice(openParenIndex + 1);
}

function stripOnePairQuotes(token) {
  if (token.length >= 2) {
    const first = token[0];
    const last = token[token.length - 1];
    if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
      return token.slice(1, -1);
    }
  }
  return token;
}

function readNextShellToken(segment, startIdx) {
  let i = startIdx;
  while (i < segment.length && /\s/.test(segment[i])) i += 1;
  if (i >= segment.length) return null;

  const quote = segment[i];
  if (quote === '"' || quote === "'") {
    i += 1;
    let value = "";
    while (i < segment.length) {
      const ch = segment[i];
      if (ch === "\\" && i + 1 < segment.length) {
        value += segment[i + 1];
        i += 2;
        continue;
      }
      if (ch === quote) {
        i += 1;
        break;
      }
      value += ch;
      i += 1;
    }
    return { token: value, quoted: true, nextIndex: i };
  }

  let value = "";
  let innerQuote = "";
  while (i < segment.length) {
    const ch = segment[i];
    if (ch === "\\" && i + 1 < segment.length) {
      value += segment[i + 1];
      i += 2;
      continue;
    }
    if (innerQuote) {
      if (ch === innerQuote) innerQuote = "";
      else value += ch;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'") {
      innerQuote = ch;
      i += 1;
      continue;
    }
    if (/[\s;|&()<>]/.test(ch)) break;
    value += ch;
    i += 1;
  }
  return { token: value, quoted: false, nextIndex: i };
}

function shellStringInvokesAf(rawBody, depth = 0) {
  if (depth > 4) return false;
  const body = rawBody.replaceAll("\\n", "\n").replaceAll('\\"', '"').replaceAll("\\'", "'");

  const dashCRe = /(?:^|\s)-[A-Za-z]*c\s+("([^"\\]|\\.)*"|'([^'\\]|\\.)*')/g;
  for (const match of body.matchAll(dashCRe)) {
    const inner = stripOnePairQuotes(match[1] ?? "");
    if (shellStringInvokesAf(inner, depth + 1)) return true;
  }

  const segments = body.split(/(?:&&|\|\||[;|\n\r`()]|\$\()/);
  for (const seg of segments) {
    let cursor = 0;
    while (cursor < seg.length) {
      const tok = readNextShellToken(seg, cursor);
      if (!tok) break;
      cursor = tok.nextIndex;
      if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(tok.token)) continue;
      const base = tok.token.split(/[\\/]/).pop() ?? "";
      if (SHELL_PREFIX_WORDS.has(base)) continue;
      if (base === "af" || base === "afx") return true;
      break;
    }
  }

  return false;
}

function hasShellAfInvocation(argsText) {
  for (const match of argsText.matchAll(STRING_LITERAL_RE)) {
    const body = match[0].slice(1, -1);
    if (shellStringInvokesAf(body)) {
      return true;
    }
  }
  return false;
}

function isViolationArgs(argsText, taintedVars) {
  if (EXACT_AF_LITERAL_RE.test(argsText)) return true;
  if (AF_PATH_LITERAL_RE.test(argsText)) return true;
  if (hasShellAfInvocation(argsText)) return true;
  if (LOCKED_AF_ARG_RE.test(argsText)) return true;
  for (const name of taintedVars) {
    const varRe = new RegExp(`(?<![.\\w$])${name}(?![\\w$])`);
    if (varRe.test(argsText)) return true;
  }
  return false;
}

function isTrackedProperty(prop) {
  return NODE_CP_FNS.has(prop) || KNOWN_HELPERS.has(prop);
}

function isTrackedTarget(expr, bindings) {
  const clean = expr.trim().replaceAll("?.", ".");
  const bracketMatch = /^([A-Za-z_$][\w$]*)\[\s*(["'`])([A-Za-z_$][\w$]*)\2\s*\]$/.exec(clean);
  if (bracketMatch) {
    const recv = bracketMatch[1] ?? "";
    const prop = bracketMatch[3] ?? "";
    return bindings.namespaces.has(recv) && isTrackedProperty(prop);
  }
  const dotParts = clean.split(".");
  if (dotParts.length === 2) {
    const recv = (dotParts[0] ?? "").trim();
    const prop = (dotParts[1] ?? "").trim();
    if (bindings.namespaces.has(recv) && isTrackedProperty(prop)) return true;
    if (KNOWN_HELPERS.has(prop)) return true;
    if ((recv === "this" || recv === "supervisor") && NODE_CP_NO_EXEC.has(prop)) return true;
    return false;
  }
  if (dotParts.length === 1) {
    const id = dotParts[0] ?? "";
    return bindings.callables.has(id) || KNOWN_HELPERS.has(id) || NODE_CP_FNS.has(id);
  }
  return false;
}

function isPrecededByMemberOrDecl(text, index) {
  let i = index - 1;
  while (i >= 0 && /\s/.test(text[i])) i -= 1;
  if (i < 0) return false;
  if (text[i] === ".") return true;
  const sliceBefore = text.slice(Math.max(0, i - 16), i + 1);
  if (/\b(?:function|class)\s*$/.test(sliceBefore)) return true;
  return false;
}

function lineNumberAt(text, index) {
  let line = 1;
  const bound = Math.min(index, text.length);
  for (let i = 0; i < bound; i += 1) {
    if (text[i] === "\n") line += 1;
  }
  return line;
}

function scanRoleWakeViolations(relPosix, stripped, violations) {
  if (relPosix === "apps/server/src/af/wake.ts") return;
  const sendRoleRe = /\.(sendRoleInput|steerRoleInput)\s*(?:\?\.\s*)?\(/g;
  for (const match of stripped.matchAll(sendRoleRe)) {
    violations.push({
      rule: "no-role-input-outside-wake",
      file: relPosix,
      line: lineNumberAt(stripped, match.index ?? 0),
      call: match[1] ?? "sendRoleInput",
    });
  }
  if (relPosix.startsWith("apps/server/src/services/orchestration/")) {
    const directSendRe = /\.sessions\s*(?:\?\.\s*)?\.\s*(send|steer)\s*\(/g;
    for (const match of stripped.matchAll(directSendRe)) {
      violations.push({
        rule: "no-role-input-outside-wake",
        file: relPosix,
        line: lineNumberAt(stripped, match.index ?? 0),
        call: `sessions.${match[1] ?? "send"}`,
      });
    }
  }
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
  if (node.type === "CallExpression") {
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
    if (AF_LEDGER_EXACT_TOKENS.has(normalized) || AF_PROTECTED_STATE_FRAGMENT_RE.test(normalized)) {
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
    if (normalized === ".agent-flow" || normalized === "agent-flow") return true;
    if (AF_LEDGER_FRAGMENT_RE.test(normalized)) return true;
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

export function scanDirectAfLedgerWrites(source, relPosix, parsed = null) {
  const ast = parsed ?? parseSourceAst(source, relPosix);
  const violations = [];
  const fsCallables = new Map();
  const fsNamespaces = new Set();
  const constBindings = new Map();

  for (const stmt of ast.program.body ?? []) {
    if (stmt.type !== "ImportDeclaration") continue;
    if (stmt.importKind === "type") continue;
    const spec = stmt.source?.value;
    if (typeof spec !== "string" || !FS_MODULE_SPECIFIER_RE.test(spec)) continue;
    for (const item of stmt.specifiers ?? []) {
      if (item.type === "ImportDefaultSpecifier" || item.type === "ImportNamespaceSpecifier") {
        fsNamespaces.add(item.local.name);
      } else if (item.type === "ImportSpecifier" && item.importKind !== "type") {
        const imported =
          item.imported.type === "Identifier" ? item.imported.name : String(item.imported.value);
        if (FS_WRITE_FNS.has(imported)) {
          fsCallables.set(item.local.name, imported);
        }
      }
    }
  }

  walkEstree(ast.program, (node) => {
    if (node.type === "VariableDeclarator" && node.id?.type === "Identifier" && node.init) {
      constBindings.set(node.id.name, node.init);
      const init = unwrapExpr(node.init);
      if (
        init?.type === "CallExpression" &&
        init.callee?.type === "Identifier" &&
        init.callee.name === "require" &&
        init.arguments?.length === 1 &&
        init.arguments[0]?.type === "Literal" &&
        typeof init.arguments[0].value === "string" &&
        FS_MODULE_SPECIFIER_RE.test(init.arguments[0].value)
      ) {
        fsNamespaces.add(node.id.name);
      }
    }
  });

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
    const writeName = resolveFsWriteName(node.callee);
    if (!writeName) return;
    const baseFn = writeName.split(".").pop() ?? writeName;
    if ((baseFn === "open" || baseFn === "openSync") && isReadOnlyOpenMode(node)) return;
    const pathArgs =
      baseFn === "rename" || baseFn === "renameSync"
        ? (node.arguments ?? []).slice(0, 2)
        : (node.arguments ?? []).slice(0, 1);
    const fragments = [];
    for (const arg of pathArgs) {
      collectStringFragments(arg, constBindings, fragments);
    }
    if (fragmentsReferenceAfLedger(fragments, relPosix)) {
      violations.push({
        rule: "no-direct-af-ledger-write",
        file: relPosix,
        line: lineNumberAt(source, node.start ?? 0),
        call: writeName,
      });
    }
  });

  return violations;
}

function isQaBoundaryFile(relPosix) {
  return QA_BOUNDARY_PREFIXES.some((prefix) => relPosix.startsWith(prefix));
}

function staticStringValue(rawNode) {
  const node = unwrapExpr(rawNode);
  if (!node) return null;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (
    node.type === "TemplateLiteral" &&
    node.expressions.length === 0 &&
    node.quasis.length === 1
  ) {
    return node.quasis[0]?.value?.cooked ?? node.quasis[0]?.value?.raw ?? null;
  }
  if (node.type === "BinaryExpression" && node.operator === "+") {
    const left = staticStringValue(node.left);
    const right = staticStringValue(node.right);
    if (left !== null && right !== null) return left + right;
  }
  return null;
}

function resolveAfSubpath(specifier, relPosix) {
  const cleaned = specifier
    .trim()
    .replaceAll("\\", "/")
    .replace(/[?#].*$/, "");
  if (!cleaned) return null;

  let normalized;
  if (cleaned.startsWith(".")) {
    normalized = posix.normalize(posix.join(posix.dirname(relPosix), cleaned));
  } else if (cleaned.startsWith(AF_SERVER_SRC_PREFIX) || cleaned === "apps/server/src/af") {
    normalized = posix.normalize(cleaned);
  } else if (cleaned.startsWith("af/") || cleaned === "af") {
    normalized = posix.normalize(`${AF_SERVER_SRC_PREFIX}${cleaned.slice(2).replace(/^\//, "")}`);
  } else {
    return null;
  }

  const withoutExt = normalized
    .replace(/\/+$/, "")
    .replace(STRIP_MODULE_EXT_RE, "")
    .replace(/\/index$/, "");
  if (withoutExt === "apps/server/src/af") return "";
  if (!withoutExt.startsWith(AF_SERVER_SRC_PREFIX)) return null;
  return withoutExt.slice(AF_SERVER_SRC_PREFIX.length);
}

function isForbiddenQaAfSpecifier(specifier, relPosix) {
  const afSubpath = resolveAfSubpath(specifier, relPosix);
  if (afSubpath === null) return false;
  return !QA_ALLOWED_AF_SUBPATHS.has(afSubpath);
}

export function scanQaAfImports(source, relPosix, parsed = null) {
  if (!isQaBoundaryFile(relPosix)) return [];
  const ast = parsed ?? parseSourceAst(source, relPosix);
  const violations = [];

  const checkSpecifier = (specifier, node) => {
    if (typeof specifier !== "string") return;
    if (!isForbiddenQaAfSpecifier(specifier, relPosix)) return;
    violations.push({
      rule: "no-af-import-from-qa",
      file: relPosix,
      line: lineNumberAt(source, node.start ?? 0),
      call: specifier,
    });
  };

  walkEstree(ast.program, (node) => {
    if (
      node.type === "ImportDeclaration" ||
      node.type === "ExportNamedDeclaration" ||
      node.type === "ExportAllDeclaration"
    ) {
      checkSpecifier(node.source?.value, node);
      return;
    }
    if (node.type === "ImportExpression") {
      checkSpecifier(staticStringValue(node.source), node);
      return;
    }
    if (
      node.type === "TSImportEqualsDeclaration" &&
      node.moduleReference?.type === "TSExternalModuleReference"
    ) {
      checkSpecifier(node.moduleReference.expression?.value, node);
      return;
    }
    if (node.type === "CallExpression") {
      const callee = unwrapExpr(node.callee);
      if (callee?.type === "Identifier" && callee.name === "require") {
        checkSpecifier(staticStringValue(node.arguments?.[0]), node);
      }
    }
  });

  return violations;
}

function collectMemberChain(rawExpr) {
  const props = [];
  let cur = unwrapExpr(rawExpr);
  while (cur?.type === "MemberExpression") {
    const prop = memberPropertyName(cur);
    if (!prop) return null;
    props.unshift({ name: prop, start: cur.start ?? 0 });
    cur = unwrapExpr(cur.object);
  }
  if (cur?.type !== "Identifier") return null;
  return { root: cur.name, props };
}

function isStringLiteralExpr(rawNode) {
  const node = unwrapExpr(rawNode);
  if (!node) return false;
  if (node.type === "Literal" && typeof node.value === "string") return true;
  if (node.type === "TemplateLiteral" && node.expressions.length === 0) return true;
  return false;
}

function isNonEmptyStringLiteralExpr(rawNode) {
  const node = unwrapExpr(rawNode);
  if (!node) return false;
  if (node.type === "Literal" && typeof node.value === "string") {
    return node.value.trim().length > 0;
  }
  if (node.type === "TemplateLiteral") {
    return (node.quasis ?? []).some(
      (q) => (q.value?.cooked ?? q.value?.raw ?? "").trim().length > 0,
    );
  }
  return false;
}

function isPlaywrightConditionalReasonedSkip(callNode, chain) {
  if (chain.root !== "test") return false;
  if (chain.props.length !== 1 || chain.props[0]?.name !== "skip") return false;
  const args = callNode.arguments ?? [];
  if (args.length !== 2) return false;
  if (isStringLiteralExpr(args[0])) return false;
  return isNonEmptyStringLiteralExpr(args[1]);
}

function isAlwaysTruthySkipIf(callNode) {
  const arg = unwrapExpr(callNode.arguments?.[0]);
  if (!arg) return true;
  if (arg.type === "Literal") {
    return Boolean(arg.value);
  }
  if (arg.type === "UnaryExpression" && arg.operator === "!") {
    const inner = unwrapExpr(arg.argument);
    if (inner?.type === "Literal") return !inner.value;
  }
  return false;
}

export function scanTestHygieneAst(source, relPosix, parsed = null) {
  const ast = parsed ?? parseSourceAst(source, relPosix);
  const violations = [];

  walkEstree(ast.program, (node) => {
    if (node.type !== "CallExpression") return;
    const callee = unwrapExpr(node.callee);
    if (!callee) return;

    if (callee.type === "Identifier") {
      if (FOCUSED_TEST_IDENTIFIERS.has(callee.name)) {
        violations.push({
          rule: "no-focused-test",
          file: relPosix,
          line: lineNumberAt(source, node.start ?? 0),
          call: callee.name,
        });
      } else if (SKIPPED_TEST_IDENTIFIERS.has(callee.name)) {
        violations.push({
          rule: "no-unreasoned-test-skip",
          file: relPosix,
          line: lineNumberAt(source, node.start ?? 0),
          call: callee.name,
        });
      }
      return;
    }

    if (callee.type === "MemberExpression") {
      const chain = collectMemberChain(callee);
      if (!chain || !TEST_ROOT_NAMES.has(chain.root)) return;
      for (const prop of chain.props) {
        if (prop.name === "only") {
          violations.push({
            rule: "no-focused-test",
            file: relPosix,
            line: lineNumberAt(source, node.start ?? 0),
            call: `${chain.root}.only`,
          });
          return;
        }
        if (prop.name === "todo") {
          violations.push({
            rule: "no-unreasoned-test-skip",
            file: relPosix,
            line: lineNumberAt(source, node.start ?? 0),
            call: `${chain.root}.todo`,
          });
          return;
        }
        if (prop.name === "skipIf") {
          if (isAlwaysTruthySkipIf(node)) {
            violations.push({
              rule: "no-unreasoned-test-skip",
              file: relPosix,
              line: lineNumberAt(source, node.start ?? 0),
              call: `${chain.root}.skipIf`,
            });
          }
          return;
        }
        if (prop.name === "skip") {
          if (!isPlaywrightConditionalReasonedSkip(node, chain)) {
            violations.push({
              rule: "no-unreasoned-test-skip",
              file: relPosix,
              line: lineNumberAt(source, node.start ?? 0),
              call: `${chain.root}.skip`,
            });
          }
          return;
        }
      }
    }
  });

  return violations;
}

function classifyLowValueComment(comment) {
  const isSingleLine = comment.type === "Line";
  if (!isSingleLine && comment.value.startsWith("*")) return null;
  const body = isSingleLine
    ? comment.value.trim()
    : comment.value
        .split(/\r?\n/)
        .map((line) => line.replace(/^\s*\*\s?/, "").trim())
        .filter(Boolean)
        .join(" ")
        .trim();

  if (!body) return "empty-comment";
  if (/\b(?:SPDX-License-Identifier|Copyright|Licensed under)\b/i.test(body)) return null;
  if (/^@ts-(?:ignore|nocheck)\b/.test(body)) return "unsafe-ts-suppression";
  if (/^@ts-expect-error\b/.test(body) && !COMMENT_ISSUE_REF_RE.test(body)) {
    return "unlinked-ts-expect-error";
  }
  if (/^(?:eslint-disable|biome-ignore)\b/.test(body)) {
    if (!/:\s*\S+/.test(body)) return "unjustified-lint-suppression";
    return null;
  }
  if (COMMENT_BANNER_RE.test(body)) return "section-banner";
  if (COMMENT_TODO_RE.test(body) && !COMMENT_ISSUE_REF_RE.test(body)) return "unlinked-todo";
  if (COMMENT_EXCUSE_RE.test(body)) return "constraint-excuse";
  if (isSingleLine && COMMENT_NARRATING_RE.test(body)) return "narrating-comment";
  if (isSingleLine && COMMENT_CODE_RE.test(body)) return "commented-out-code";
  return null;
}

export function scanLowValueComments(source, relPosix, parsed = null) {
  const ast = parsed ?? parseSourceAst(source, relPosix);
  const violations = [];
  for (const comment of ast.comments ?? []) {
    const reason = classifyLowValueComment(comment);
    if (reason) {
      violations.push({
        rule: "no-low-value-comments",
        file: relPosix,
        line: lineNumberAt(source, comment.start ?? 0),
        call: reason,
      });
    }
  }
  return violations;
}

export function scanDiffLowValueComments(rootDir, baseRef = "HEAD") {
  const gitTopLevel = execFileSync("git", ["rev-parse", "--show-toplevel"], {
    cwd: rootDir,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  }).replace(/[\r\n]+$/, "");
  const diff = execFileSync("git", ["diff", "--unified=0", baseRef, "--", "."], {
    cwd: rootDir,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    stdio: ["ignore", "pipe", "ignore"],
  });
  const addedLinesByFile = new Map();
  let currentFile = null;
  let currentLine = 0;

  for (const line of diff.split(/\r?\n/)) {
    if (line.startsWith("+++ b/")) {
      currentFile = line.slice(6);
      continue;
    }
    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunk) {
      currentLine = Number(hunk[1]);
      continue;
    }
    if (!currentFile) continue;
    if (line.startsWith("+") && !line.startsWith("+++")) {
      let set = addedLinesByFile.get(currentFile);
      if (!set) {
        set = new Set();
        addedLinesByFile.set(currentFile, set);
      }
      set.add(currentLine);
      currentLine += 1;
    } else if (!line.startsWith("-")) {
      currentLine += 1;
    }
  }

  const violations = [];
  for (const [relFile, lineSet] of addedLinesByFile.entries()) {
    if (!CHECKED_EXTENSIONS.has(extname(relFile))) continue;
    const candidate = resolve(gitTopLevel, relFile);
    let raw;
    try {
      raw = readFileSync(candidate, "utf8");
    } catch {
      continue;
    }
    for (const v of scanLowValueComments(raw, relFile)) {
      if (lineSet.has(v.line)) {
        violations.push(v);
      }
    }
  }
  return violations;
}

export function scanAfBoundaries(rootDir) {
  const violations = [];
  for (const { fullPath, relPosix } of collectSourceFiles(rootDir)) {
    const raw = readFileSync(fullPath, "utf8");
    const parsed = parseSourceAst(raw, relPosix);
    const stripped = stripCommentsPreservingStrings(raw);
    scanRoleWakeViolations(relPosix, stripped, violations);
    violations.push(...scanDirectAfLedgerWrites(raw, relPosix, parsed));
    violations.push(...scanQaAfImports(raw, relPosix, parsed));
    if (isAfOwnedCommentChecked(relPosix)) {
      violations.push(...scanLowValueComments(raw, relPosix, parsed));
    }

    const bindings = collectTrackedBindings(stripped);
    const seenOffsets = new Set();

    const record = (matchIndex, callLabel, openParenIndex) => {
      if (seenOffsets.has(openParenIndex)) return;
      seenOffsets.add(openParenIndex);
      const argsText = extractCallArguments(stripped, openParenIndex);
      if (isViolationArgs(argsText, bindings.taintedVars)) {
        violations.push({
          rule: "no-af-outside-invoker",
          file: relPosix,
          line: lineNumberAt(stripped, matchIndex),
          call: callLabel,
        });
      }
    };

    const indirectRe = /\(\s*0\s*,\s*([^)]+?)\s*\)\s*(?:\?\.\s*)?\(/g;
    for (const match of stripped.matchAll(indirectRe)) {
      const target = match[1] ?? "";
      if (!isTrackedTarget(target, bindings)) continue;
      const idx = match.index ?? 0;
      const openIdx = idx + match[0].length - 1;
      record(idx, target.trim(), openIdx);
    }

    const inlineModuleRe =
      /(?:\brequire\s*\(\s*(["'])(?:node:)?child_process\1\s*\)|\(\s*await\s+import\s*\(\s*(["'])(?:node:)?child_process\2\s*\)\s*\))\s*(?:\?\.)?\s*\.\s*([A-Za-z_$][\w$]*)\s*(?:\?\.\s*)?\(/g;
    for (const match of stripped.matchAll(inlineModuleRe)) {
      const prop = match[3] ?? "";
      if (!isTrackedProperty(prop)) continue;
      const idx = match.index ?? 0;
      const openIdx = idx + match[0].length - 1;
      record(idx, `child_process.${prop}`, openIdx);
    }

    const bracketRe =
      /\b([A-Za-z_$][\w$]*)\s*(?:\?\.)?\s*\[\s*(["'`])([A-Za-z_$][\w$]*)\2\s*\]\s*(?:\?\.\s*)?\(/g;
    for (const match of stripped.matchAll(bracketRe)) {
      const recv = match[1] ?? "";
      const prop = match[3] ?? "";
      if (!bindings.namespaces.has(recv) && !KNOWN_HELPERS.has(prop)) continue;
      const idx = match.index ?? 0;
      const openIdx = idx + match[0].length - 1;
      record(idx, `${recv}["${prop}"]`, openIdx);
    }

    const dotOrBareRe =
      /(?:([A-Za-z_$][\w$]*)\s*(?:\?\.)?\s*\.\s*)?([A-Za-z_$][\w$]*)\s*(?:\?\.\s*)?\(/g;
    for (const match of stripped.matchAll(dotOrBareRe)) {
      const recv = match[1] ?? "";
      const prop = match[2] ?? "";
      const idx = match.index ?? 0;
      if (NON_CALL_KEYWORDS.has(prop)) continue;
      if (!recv && isPrecededByMemberOrDecl(stripped, idx)) continue;
      const expr = recv ? `${recv}.${prop}` : prop;
      if (!isTrackedTarget(expr, bindings)) continue;
      const openIdx = idx + match[0].length - 1;
      record(idx, expr, openIdx);
    }
  }

  for (const { fullPath, relPosix } of collectTestFiles(rootDir)) {
    const raw = readFileSync(fullPath, "utf8");
    violations.push(...scanTestHygieneAst(raw, relPosix));
  }

  return violations;
}

function parseCliArgs(argv) {
  const rootIdx = argv.indexOf("--root");
  const rootDir =
    rootIdx !== -1 && argv[rootIdx + 1]
      ? resolve(argv[rootIdx + 1])
      : fileURLToPath(new URL("..", import.meta.url));
  const diffIdx = argv.indexOf("--check-diff-comments");
  const checkDiffComments = diffIdx !== -1;
  const baseRef =
    diffIdx !== -1 && argv[diffIdx + 1] && !argv[diffIdx + 1].startsWith("-")
      ? argv[diffIdx + 1]
      : "HEAD";
  return { rootDir, checkDiffComments, baseRef };
}

const RULE_VIOLATION_KINDS = {
  "no-af-outside-invoker": "af/afx invocation",
  "no-role-input-outside-wake": "role input outside wake.ts",
  "no-direct-af-ledger-write": "direct .agent-flow ledger/control write",
  "no-af-import-from-qa": "af invoker/mutator import from qa",
  "no-focused-test": "focused test (.only/fit/fdescribe)",
  "no-unreasoned-test-skip": "skipped or todo test",
  "no-low-value-comments": "ADR-0001 low-value comment",
};

function formatViolationKind(rule) {
  return RULE_VIOLATION_KINDS[rule] ?? "af/afx invocation";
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
  const { rootDir, checkDiffComments, baseRef } = parseCliArgs(process.argv.slice(2));
  if (!statSync(rootDir).isDirectory()) {
    console.error(`lint-af-boundaries: target is not a directory: ${rootDir}`);
    process.exit(1);
  }
  const violations = checkDiffComments
    ? scanDiffLowValueComments(rootDir, baseRef)
    : scanAfBoundaries(rootDir);
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(
        `[${v.rule}] ${v.file}:${v.line} forbidden ${formatViolationKind(v.rule)} via ${v.call}`,
      );
    }
    process.exit(1);
  }
}
