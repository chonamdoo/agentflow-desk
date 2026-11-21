import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ALLOWED_FILES = new Set([
  "apps/server/src/af/invoke.ts",
  "packages/providers/src/util/scope.ts",
  "scripts/lint-af-boundaries.mjs",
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

const CHECKED_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".mjs"]);

const CHILD_PROCESS_IMPORT_RE = /["'](?:node:child_process|child_process|cross-spawn)["']/;
const ANY_CALL_RE = /(?<![.\w$])(?:[\w$]+\.)*([\w$]+)\s*\(/g;
const PROCESS_OR_LOOKUP_CALL_RE =
  /(?<![.\w$])(?:[\w$]+\.)*(spawn|spawnSync|exec|execSync|execFile|execFileSync|fork|spawnResolved|runCommand|runTool|runShell|resolveExecutable|resolveTool|findExecutable|quickLocate)\s*\(/g;

const EXACT_AF_LITERAL_RE = /["'`]afx?["'`]/;
const AF_PATH_LITERAL_RE = /["'`][^"'`\n]*[\\/]afx?["'`]/;
const SHELL_AF_COMMAND_RE =
  /(?:^|[;|&(\n`]|\b(?:sh|bash|zsh)\s+-[a-z]*c\s+|&&|\|\|)\s*(?:[^\s"'`]*[\\/])?afx?(?=$|\s|[;|&)"'`])/;
const LOCKED_AF_ARG_RE =
  /\b(?:afPath|afExe|afBin|afCommand|lockedAf)\b|\.af\.path\b|readLockedAfPath|readToolsLock|tools\.lock\.json/;
const STRING_LITERAL_RE = /"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`/g;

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

function hasShellAfInvocation(argsText) {
  for (const match of argsText.matchAll(STRING_LITERAL_RE)) {
    const body = match[0].slice(1, -1);
    if (SHELL_AF_COMMAND_RE.test(body)) {
      return true;
    }
  }
  return false;
}

function isViolationArgs(fnName, argsText) {
  if (EXACT_AF_LITERAL_RE.test(argsText)) return true;
  if (AF_PATH_LITERAL_RE.test(argsText)) return true;
  if (hasShellAfInvocation(argsText)) return true;
  if (fnName !== "exec" && LOCKED_AF_ARG_RE.test(argsText)) return true;
  if (fnName === "exec" && LOCKED_AF_ARG_RE.test(argsText)) return true;
  return false;
}

function lineNumberAt(text, index) {
  let line = 1;
  for (let i = 0; i < index; i += 1) {
    if (text[i] === "\n") line += 1;
  }
  return line;
}

export function scanAfBoundaries(rootDir) {
  const violations = [];
  for (const { fullPath, relPosix } of collectSourceFiles(rootDir)) {
    const raw = readFileSync(fullPath, "utf8");
    const stripped = stripCommentsPreservingStrings(raw);
    const hasChildProcess = CHILD_PROCESS_IMPORT_RE.test(stripped);
    const matcher = hasChildProcess ? ANY_CALL_RE : PROCESS_OR_LOOKUP_CALL_RE;
    matcher.lastIndex = 0;
    for (const match of stripped.matchAll(matcher)) {
      const fnName = match[1];
      if (fnName === "import" || fnName === "require") continue;
      const matchIndex = match.index ?? 0;
      const openParenIndex = matchIndex + match[0].length - 1;
      const argsText = extractCallArguments(stripped, openParenIndex);
      if (isViolationArgs(fnName, argsText)) {
        violations.push({
          rule: "no-af-outside-invoker",
          file: relPosix,
          line: lineNumberAt(stripped, matchIndex),
          call: fnName,
        });
      }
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
      console.error(
        `[no-af-outside-invoker] ${v.file}:${v.line} forbidden af/afx invocation via ${v.call}()`,
      );
    }
    process.exit(1);
  }
}
