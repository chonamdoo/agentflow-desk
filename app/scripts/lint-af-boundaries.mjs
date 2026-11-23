import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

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

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".cts", ".mjs", ".js", ".cjs"]);

const PROCESS_MODULE_SPECIFIER_RE = /^(?:node:)?child_process$|^cross-spawn$|^execa(?:\/.*)?$/;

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
  for (let i = 0; i < index; i += 1) {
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

export function scanAfBoundaries(rootDir) {
  const violations = [];
  for (const { fullPath, relPosix } of collectSourceFiles(rootDir)) {
    const raw = readFileSync(fullPath, "utf8");
    const stripped = stripCommentsPreservingStrings(raw);
    scanRoleWakeViolations(relPosix, stripped, violations);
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
  return violations;
}

function parseRootArg(argv) {
  const idx = argv.indexOf("--root");
  if (idx !== -1 && argv[idx + 1]) {
    return resolve(argv[idx + 1]);
  }
  return fileURLToPath(new URL("..", import.meta.url));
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
  const targetRoot = parseRootArg(process.argv.slice(2));
  if (!statSync(targetRoot).isDirectory()) {
    console.error(`no-af-outside-invoker: target is not a directory: ${targetRoot}`);
    process.exit(1);
  }
  const violations = scanAfBoundaries(targetRoot);
  if (violations.length > 0) {
    for (const v of violations) {
      const kind =
        v.rule === "no-role-input-outside-wake"
          ? "role input outside wake.ts"
          : "af/afx invocation";
      console.error(`[${v.rule}] ${v.file}:${v.line} forbidden ${kind} via ${v.call}()`);
    }
    process.exit(1);
  }
}
