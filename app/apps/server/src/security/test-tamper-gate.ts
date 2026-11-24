export type ChangedFileStatus =
  | "added"
  | "modified"
  | "deleted"
  | "renamed"
  | "copied"
  | "type_changed";

export interface ChangedFileEntry {
  readonly path: string;
  readonly status: ChangedFileStatus;
  readonly previousPath?: string;
}

export type TamperRuleId =
  | "deleted_test_file"
  | "skipped_or_disabled_test"
  | "lint_or_type_suppression"
  | "protected_profile_or_hook_edit"
  | "missing_lockfile_update"
  | "unpinned_dependency_range"
  | "diff_size_limit_exceeded"
  | "invalid_diff_path";

export interface TamperViolation {
  readonly ruleId: TamperRuleId;
  readonly file: string;
  readonly line: number;
  readonly message: string;
  readonly snippet?: string;
}

export interface TestTamperGateOptions {
  readonly unifiedDiff: string;
  readonly changedFiles?: readonly ChangedFileEntry[];
  readonly humanOverride?: boolean;
  readonly enforceLockfileSync?: boolean;
  readonly maxDiffBytes?: number;
}

export interface TestTamperGateResult {
  readonly passed: boolean;
  readonly violations: readonly TamperViolation[];
  readonly inspectedFiles: readonly string[];
}

interface ParsedDiffFile {
  path: string;
  previousPath?: string;
  deleted: boolean;
  added: boolean;
  renamed: boolean;
  addedLines: Array<{ readonly line: number; readonly content: string }>;
}

const DEFAULT_MAX_DIFF_BYTES = 16 * 1024 * 1024;
const MIN_MAX_DIFF_BYTES = 1024;
const MAX_ALLOWED_DIFF_BYTES = 64 * 1024 * 1024;

const TEST_DIR_SEGMENT_RE = /^(?:test|tests|__tests__|e2e|spec|specs|evals)$/i;
const TEST_FILENAME_RE =
  /(?:^|[./_-])(?:test|spec)\.[A-Za-z0-9]+$|^test_[^/]+\.[A-Za-z0-9]+$|_(?:test|spec)\.[A-Za-z0-9]+$/i;
const GATE_PATH_SEGMENTS = [".github/workflows", ".agent-flow/profiles", ".git/hooks"];
const GATE_FILENAME_RE =
  /^(?:biome\.jsonc?|eslint\.config\.[A-Za-z0-9]+|\.eslintrc(?:\.[A-Za-z0-9]+)?|lint-[A-Za-z0-9_.-]+)$/i;

const SKIP_TEST_PATTERNS: readonly RegExp[] = [
  /(?:^|[^A-Za-z0-9_$])(?:it|test|describe|suite|context|specify)\s*\.\s*(?:skip|skipIf|todo|only|fixme)\s*\(/,
  /\.\s*skip\s*\(/,
  /(?:^|[^A-Za-z0-9_$])(?:xit|xtest|xdescribe|fit|fdescribe)\s*\(/,
  /\bpytest\s*\.\s*mark\s*\.\s*(?:skip|skipif|xfail)\b/,
  /\bpytest\s*\.\s*(?:skip|xfail)\s*\(/,
  /@unittest\s*\.\s*skip(?:If|Unless)?\b/,
  /\bxfail\b/,
  /#\s*\[\s*ignore(?:\s*=|\s*\])/,
];

const SUPPRESSION_PRAGMA_PATTERNS: readonly RegExp[] = [
  /@ts-ignore\b/,
  /@ts-expect-error\b/,
  /@ts-nocheck\b/,
  /\beslint-disable(?:-next-line|-line)?\b/,
  /\bbiome-ignore\b/,
  /#\s*\[\s*allow\s*\(/,
  /#\s*noqa\b/,
  /#\s*type:\s*ignore\b/,
];

const PACKAGE_JSON_NON_DEP_KEYS = new Set([
  "name",
  "version",
  "description",
  "license",
  "author",
  "main",
  "module",
  "types",
  "typings",
  "type",
  "private",
  "packageManager",
  "homepage",
  "repository",
  "bugs",
  "sideEffects",
  "engines",
  "os",
  "cpu",
  "bin",
  "files",
  "keywords",
  "workspaces",
  "scripts",
  "exports",
  "imports",
]);

const PACKAGE_JSON_UNPINNED_VALUES = new Set([
  "*",
  "latest",
  "next",
  "canary",
  "alpha",
  "beta",
  "rc",
  "x",
  "X",
  ">=0",
  ">=0.0.0",
  "",
]);

const MANIFEST_TO_LOCKFILE: Readonly<Record<string, string>> = Object.freeze({
  "package.json": "pnpm-lock.yaml",
  "Cargo.toml": "Cargo.lock",
  "pyproject.toml": "uv.lock",
});

function compareCodeUnits(a: string, b: string): number {
  if (a === b) return 0;
  return a < b ? -1 : 1;
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

function unquoteGitPath(raw: string): string {
  const trimmed = raw.trim();
  if (!(trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2)) {
    return trimmed;
  }
  const inner = trimmed.slice(1, -1);
  let out = "";
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (ch === "\\" && i + 1 < inner.length) {
      const next = inner[i + 1];
      if (next === '"' || next === "\\") {
        out += next;
        i += 1;
        continue;
      }
      if (next === "t") {
        out += "\t";
        i += 1;
        continue;
      }
      if (next === "n") {
        out += "\n";
        i += 1;
        continue;
      }
    }
    out += ch ?? "";
  }
  return out;
}

function normalizeRepoPath(
  rawPath: string,
): { readonly ok: true; readonly path: string } | { readonly ok: false } {
  const unquoted = unquoteGitPath(rawPath);
  if (unquoted.length === 0 || hasControlChars(unquoted)) {
    return { ok: false };
  }
  const slashed = unquoted.replaceAll("\\", "/");
  const strippedPrefix =
    slashed.startsWith("a/") || slashed.startsWith("b/") ? slashed.slice(2) : slashed;
  const parts = strippedPrefix.split("/");
  const stack: string[] = [];
  for (const part of parts) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (stack.length === 0) return { ok: false };
      stack.pop();
      continue;
    }
    stack.push(part);
  }
  if (stack.length === 0) return { ok: false };
  return { ok: true, path: stack.join("/") };
}

function basenameOf(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx >= 0 ? filePath.slice(idx + 1) : filePath;
}

function dirnameOf(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx >= 0 ? filePath.slice(0, idx) : "";
}

export function isTestFilePath(filePath: string): boolean {
  const segments = filePath.split("/");
  const fileName = segments[segments.length - 1] ?? "";
  if (TEST_FILENAME_RE.test(fileName)) return true;
  for (let i = 0; i < segments.length - 1; i += 1) {
    const seg = segments[i];
    if (seg !== undefined && TEST_DIR_SEGMENT_RE.test(seg)) return true;
  }
  return false;
}

export function isTestOrGatePath(filePath: string): boolean {
  if (isTestFilePath(filePath)) return true;
  const lower = filePath.toLowerCase();
  for (const prefix of GATE_PATH_SEGMENTS) {
    if (lower === prefix || lower.startsWith(`${prefix}/`) || lower.includes(`/${prefix}/`)) {
      return true;
    }
  }
  return GATE_FILENAME_RE.test(basenameOf(filePath));
}

export function isProtectedWorkerPath(filePath: string): boolean {
  const lower = filePath.toLowerCase();
  return (
    lower === ".agent-flow/profiles" ||
    lower.startsWith(".agent-flow/profiles/") ||
    lower.includes("/.agent-flow/profiles/") ||
    lower === ".git/hooks" ||
    lower.startsWith(".git/hooks/") ||
    lower.includes("/.git/hooks/")
  );
}

function parseDiffGitHeader(line: string): { oldPath: string; newPath: string } | null {
  const prefix = "diff --git ";
  if (!line.startsWith(prefix)) return null;
  const rest = line.slice(prefix.length).trim();
  const tokens: string[] = [];
  let i = 0;
  while (i < rest.length && tokens.length < 2) {
    while (i < rest.length && rest[i] === " ") i += 1;
    if (i >= rest.length) break;
    if (rest[i] === '"') {
      const start = i;
      i += 1;
      while (i < rest.length) {
        if (rest[i] === "\\") {
          i += 2;
          continue;
        }
        if (rest[i] === '"') {
          i += 1;
          break;
        }
        i += 1;
      }
      tokens.push(rest.slice(start, i));
    } else {
      const start = i;
      while (i < rest.length && rest[i] !== " ") i += 1;
      tokens.push(rest.slice(start, i));
    }
  }
  if (tokens.length !== 2 || !tokens[0] || !tokens[1]) return null;
  return { oldPath: tokens[0], newPath: tokens[1] };
}

function parseUnifiedDiff(unifiedDiff: string, violations: TamperViolation[]): ParsedDiffFile[] {
  const files: ParsedDiffFile[] = [];
  let current: ParsedDiffFile | null = null;
  let currentNewLine = 0;
  let inHunk = false;

  const lines = unifiedDiff.split(/\r?\n/);
  for (const rawLine of lines) {
    if (rawLine.startsWith("diff --git ")) {
      inHunk = false;
      currentNewLine = 0;
      const header = parseDiffGitHeader(rawLine);
      if (!header) {
        current = null;
        violations.push({
          ruleId: "invalid_diff_path",
          file: "<diff>",
          line: 1,
          message: "Malformed diff --git header",
        });
        continue;
      }
      const oldNorm = normalizeRepoPath(header.oldPath);
      const newNorm = normalizeRepoPath(header.newPath);
      if (!oldNorm.ok || !newNorm.ok) {
        current = null;
        violations.push({
          ruleId: "invalid_diff_path",
          file: header.newPath,
          line: 1,
          message: "Diff header contains invalid or traversing path",
        });
        continue;
      }
      current = {
        path: newNorm.path,
        previousPath: oldNorm.path !== newNorm.path ? oldNorm.path : undefined,
        deleted: false,
        added: false,
        renamed: oldNorm.path !== newNorm.path,
        addedLines: [],
      };
      files.push(current);
      continue;
    }

    if (rawLine.startsWith("deleted file mode ")) {
      if (current) current.deleted = true;
      continue;
    }
    if (rawLine.startsWith("new file mode ")) {
      if (current) current.added = true;
      continue;
    }
    if (rawLine.startsWith("rename from ")) {
      const norm = normalizeRepoPath(rawLine.slice("rename from ".length));
      if (current && norm.ok) {
        current.previousPath = norm.path;
        current.renamed = true;
      }
      continue;
    }
    if (rawLine.startsWith("rename to ")) {
      const norm = normalizeRepoPath(rawLine.slice("rename to ".length));
      if (current && norm.ok) {
        current.path = norm.path;
        current.renamed = true;
      }
      continue;
    }
    if (rawLine.startsWith("--- ")) {
      const target = rawLine.slice(4).trim();
      if (target === "/dev/null") {
        if (current) current.added = true;
      } else if (!current) {
        const norm = normalizeRepoPath(target);
        if (norm.ok) {
          current = {
            path: norm.path,
            deleted: false,
            added: false,
            renamed: false,
            addedLines: [],
          };
          files.push(current);
        } else {
          violations.push({
            ruleId: "invalid_diff_path",
            file: target,
            line: 1,
            message: "Diff --- header contains invalid or traversing path",
          });
        }
      }
      continue;
    }
    if (rawLine.startsWith("+++ ")) {
      const target = rawLine.slice(4).trim();
      if (target === "/dev/null") {
        if (current) current.deleted = true;
      } else {
        const norm = normalizeRepoPath(target);
        if (!norm.ok) {
          violations.push({
            ruleId: "invalid_diff_path",
            file: target,
            line: 1,
            message: "Diff +++ header contains invalid or traversing path",
          });
          current = null;
          continue;
        }
        if (!current) {
          current = {
            path: norm.path,
            deleted: false,
            added: false,
            renamed: false,
            addedLines: [],
          };
          files.push(current);
        } else {
          current.path = norm.path;
        }
      }
      continue;
    }

    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(rawLine);
    if (hunk) {
      currentNewLine = Number(hunk[1]);
      inHunk = true;
      continue;
    }

    if (!current || !inHunk) continue;
    if (rawLine.startsWith("+") && !rawLine.startsWith("+++")) {
      current.addedLines.push({ line: currentNewLine, content: rawLine.slice(1) });
      currentNewLine += 1;
    } else if (rawLine.startsWith(" ")) {
      currentNewLine += 1;
    }
  }

  return files;
}

function hasMatchingLockfileInSet(
  manifestPath: string,
  touchedPaths: ReadonlySet<string>,
): boolean {
  const fileName = basenameOf(manifestPath);
  const expectedLockfile = MANIFEST_TO_LOCKFILE[fileName];
  if (!expectedLockfile) return true;
  let dir = dirnameOf(manifestPath);
  while (true) {
    const candidate = dir.length > 0 ? `${dir}/${expectedLockfile}` : expectedLockfile;
    if (touchedPaths.has(candidate)) return true;
    if (dir.length === 0) break;
    dir = dirnameOf(dir);
  }
  return false;
}

function detectUnpinnedManifestLine(manifestFileName: string, content: string): string | null {
  if (manifestFileName === "package.json") {
    const pairMatch = /^\s*"([^"]+)"\s*:\s*"([^"]*)"\s*,?\s*$/.exec(content);
    if (!pairMatch) return null;
    const key = pairMatch[1] ?? "";
    const value = (pairMatch[2] ?? "").trim();
    if (PACKAGE_JSON_NON_DEP_KEYS.has(key)) return null;
    if (value.startsWith("workspace:")) return null;
    if (PACKAGE_JSON_UNPINNED_VALUES.has(value)) {
      return `Unpinned dependency range '${value}' for '${key}' in package.json`;
    }
    if (/^(?:git\+)?http:\/\//i.test(value)) {
      return `Insecure HTTP dependency URL for '${key}' in package.json`;
    }
    if (/(?:^|\|\||\s)\*(?:\s|\|\||$)/.test(value) && !value.startsWith("npm:")) {
      return `Wildcard dependency range '${value}' for '${key}' in package.json`;
    }
    return null;
  }

  if (manifestFileName === "Cargo.toml") {
    const directWildcard = /^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
    if (directWildcard) {
      return `Unpinned Cargo dependency range '${directWildcard[2]}' for '${directWildcard[1]}'`;
    }
    const tableWildcard = /\bversion\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
    if (tableWildcard) {
      return `Unpinned Cargo dependency range '${tableWildcard[1]}'`;
    }
    return null;
  }

  if (manifestFileName === "pyproject.toml") {
    const tomlWildcard = /^\s*([A-Za-z0-9_.-]+)\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
    if (tomlWildcard) {
      return `Unpinned Python dependency range '${tomlWildcard[2]}' for '${tomlWildcard[1]}'`;
    }
    const pep508Wildcard =
      /["']([A-Za-z0-9_.-]+(?:\[[^\]]+\])?)\s*(?:==\s*\*|>=\s*0(?:\.0)*\b|@\s*http:\/\/|==\s*latest\b)/i.exec(
        content,
      );
    if (pep508Wildcard) {
      return `Unpinned or insecure Python dependency specifier for '${pep508Wildcard[1]}'`;
    }
    const versionWildcard = /\bversion\s*=\s*"\s*(\*|latest)\s*"/.exec(content);
    if (versionWildcard) {
      return `Unpinned Python dependency range '${versionWildcard[1]}'`;
    }
    return null;
  }

  return null;
}

function clampMaxDiffBytes(value: number | undefined): number {
  if (value === undefined || !Number.isFinite(value)) return DEFAULT_MAX_DIFF_BYTES;
  return Math.min(MAX_ALLOWED_DIFF_BYTES, Math.max(MIN_MAX_DIFF_BYTES, Math.trunc(value)));
}

function formatSnippet(line: string): string {
  const trimmed = line.trim();
  return trimmed.length > 140 ? `${trimmed.slice(0, 140)}...` : trimmed;
}

export function evaluateTestTamperGate(options: TestTamperGateOptions): TestTamperGateResult {
  if (typeof options.unifiedDiff !== "string") {
    throw new TypeError("evaluateTestTamperGate requires unifiedDiff to be a string");
  }
  const maxDiffBytes = clampMaxDiffBytes(options.maxDiffBytes);
  const violations: TamperViolation[] = [];

  if (Buffer.byteLength(options.unifiedDiff, "utf8") > maxDiffBytes) {
    return {
      passed: false,
      violations: [
        {
          ruleId: "diff_size_limit_exceeded",
          file: "<diff>",
          line: 1,
          message: `Unified diff exceeds maximum allowed size (${maxDiffBytes} bytes)`,
        },
      ],
      inspectedFiles: [],
    };
  }

  const humanOverride = options.humanOverride === true;
  const enforceLockfileSync = options.enforceLockfileSync !== false;

  const parsedFiles = parseUnifiedDiff(options.unifiedDiff, violations);
  const touchedPaths = new Set<string>();
  const changedManifestPaths = new Set<string>();
  const deletedFiles = new Set<string>();
  const renamedPairs: Array<{ from: string; to: string }> = [];

  for (const file of parsedFiles) {
    touchedPaths.add(file.path);
    if (file.previousPath) touchedPaths.add(file.previousPath);
    if (file.deleted) deletedFiles.add(file.path);
    if (file.renamed && file.previousPath) {
      renamedPairs.push({ from: file.previousPath, to: file.path });
    }
    if (Object.hasOwn(MANIFEST_TO_LOCKFILE, basenameOf(file.path))) {
      changedManifestPaths.add(file.path);
    }
  }

  for (const entry of options.changedFiles ?? []) {
    const normPath = normalizeRepoPath(entry.path);
    if (!normPath.ok) {
      violations.push({
        ruleId: "invalid_diff_path",
        file: entry.path,
        line: 1,
        message: "Changed file entry contains invalid or traversing path",
      });
      continue;
    }
    touchedPaths.add(normPath.path);
    if (Object.hasOwn(MANIFEST_TO_LOCKFILE, basenameOf(normPath.path))) {
      changedManifestPaths.add(normPath.path);
    }
    if (entry.status === "deleted") {
      deletedFiles.add(normPath.path);
    }
    if (entry.previousPath !== undefined) {
      const prevNorm = normalizeRepoPath(entry.previousPath);
      if (!prevNorm.ok) {
        violations.push({
          ruleId: "invalid_diff_path",
          file: entry.previousPath,
          line: 1,
          message: "Changed file previousPath contains invalid or traversing path",
        });
        continue;
      }
      touchedPaths.add(prevNorm.path);
      if (Object.hasOwn(MANIFEST_TO_LOCKFILE, basenameOf(prevNorm.path))) {
        changedManifestPaths.add(prevNorm.path);
      }
      if (entry.status === "renamed") {
        renamedPairs.push({ from: prevNorm.path, to: normPath.path });
      }
    }
  }

  for (const file of deletedFiles) {
    if (isTestFilePath(file)) {
      violations.push({
        ruleId: "deleted_test_file",
        file,
        line: 1,
        message: `Deleting existing test file '${file}' is blocked`,
      });
    }
  }

  for (const pair of renamedPairs) {
    if (isTestFilePath(pair.from) && !isTestFilePath(pair.to)) {
      violations.push({
        ruleId: "deleted_test_file",
        file: pair.from,
        line: 1,
        message: `Renaming test file '${pair.from}' to non-test path '${pair.to}' is blocked`,
      });
    }
  }

  if (!humanOverride) {
    for (const file of touchedPaths) {
      if (isProtectedWorkerPath(file)) {
        violations.push({
          ruleId: "protected_profile_or_hook_edit",
          file,
          line: 1,
          message: `Worker edit to protected path '${file}' requires explicit human override`,
        });
      }
    }
  }

  for (const file of parsedFiles) {
    const manifestName = basenameOf(file.path);
    const isManifest = Object.hasOwn(MANIFEST_TO_LOCKFILE, manifestName);
    const checkTestOrGate = isTestOrGatePath(file.path);

    for (const added of file.addedLines) {
      if (checkTestOrGate) {
        if (SKIP_TEST_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "skipped_or_disabled_test",
            file: file.path,
            line: added.line,
            message: `Skipped, focused, or disabled test construct detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
        if (SUPPRESSION_PRAGMA_PATTERNS.some((re) => re.test(added.content))) {
          violations.push({
            ruleId: "lint_or_type_suppression",
            file: file.path,
            line: added.line,
            message: `Lint or type-check suppression pragma detected in '${file.path}'`,
            snippet: formatSnippet(added.content),
          });
        }
      }

      if (isManifest) {
        const unpinnedReason = detectUnpinnedManifestLine(manifestName, added.content);
        if (unpinnedReason !== null) {
          violations.push({
            ruleId: "unpinned_dependency_range",
            file: file.path,
            line: added.line,
            message: unpinnedReason,
            snippet: formatSnippet(added.content),
          });
        }
      }
    }
  }

  if (enforceLockfileSync) {
    for (const manifestPath of changedManifestPaths) {
      if (!hasMatchingLockfileInSet(manifestPath, touchedPaths)) {
        const expectedLock = MANIFEST_TO_LOCKFILE[basenameOf(manifestPath)] ?? "lockfile";
        violations.push({
          ruleId: "missing_lockfile_update",
          file: manifestPath,
          line: 1,
          message: `Manifest '${manifestPath}' changed without matching '${expectedLock}' update`,
        });
      }
    }
  }

  const deduped = new Map<string, TamperViolation>();
  for (const violation of violations) {
    const key = `${violation.ruleId}\0${violation.file}\0${violation.line}`;
    if (!deduped.has(key)) {
      deduped.set(key, violation);
    }
  }

  const sortedViolations = [...deduped.values()].sort((a, b) => {
    const fileCmp = compareCodeUnits(a.file, b.file);
    if (fileCmp !== 0) return fileCmp;
    if (a.line !== b.line) return a.line - b.line;
    return compareCodeUnits(a.ruleId, b.ruleId);
  });

  return {
    passed: sortedViolations.length === 0,
    violations: sortedViolations,
    inspectedFiles: [...touchedPaths].sort(compareCodeUnits),
  };
}
