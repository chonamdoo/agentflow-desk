export interface ParsedAddedLine {
  readonly line: number;
  readonly content: string;
  readonly contextBefore: readonly string[];
}

export interface ParsedDiffFile {
  path: string;
  previousPath?: string;
  deleted: boolean;
  added: boolean;
  renamed: boolean;
  symlink: boolean;
  modeChangedToSymlink: boolean;
  addedLines: ParsedAddedLine[];
}

export interface DiffParseIssue {
  readonly ruleId: "invalid_diff_path" | "invalid_diff_format";
  readonly file: string;
  readonly line: number;
  readonly message: string;
}

export interface ParsedUnifiedDiff {
  readonly files: readonly ParsedDiffFile[];
  readonly issues: readonly DiffParseIssue[];
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

function isOctalDigit(ch: string | undefined): boolean {
  return ch !== undefined && ch >= "0" && ch <= "7";
}

export function unquoteGitPath(raw: string): string {
  const trimmed = raw.trim();
  if (!(trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2)) {
    return trimmed;
  }
  const inner = trimmed.slice(1, -1);
  const bytes: number[] = [];
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (ch === "\\" && i + 1 < inner.length) {
      const next = inner[i + 1];
      if (isOctalDigit(next) && isOctalDigit(inner[i + 2]) && isOctalDigit(inner[i + 3])) {
        const oct = inner.slice(i + 1, i + 4);
        bytes.push(Number.parseInt(oct, 8) & 0xff);
        i += 3;
        continue;
      }
      if (next === '"') {
        bytes.push(0x22);
        i += 1;
        continue;
      }
      if (next === "\\") {
        bytes.push(0x5c);
        i += 1;
        continue;
      }
      if (next === "t") {
        bytes.push(0x09);
        i += 1;
        continue;
      }
      if (next === "n") {
        bytes.push(0x0a);
        i += 1;
        continue;
      }
      if (next === "r") {
        bytes.push(0x0d);
        i += 1;
        continue;
      }
      if (next === "b") {
        bytes.push(0x08);
        i += 1;
        continue;
      }
      if (next === "f") {
        bytes.push(0x0c);
        i += 1;
        continue;
      }
      if (next === "v") {
        bytes.push(0x0b);
        i += 1;
        continue;
      }
      if (next === "a") {
        bytes.push(0x07);
        i += 1;
        continue;
      }
    }
    const charBytes = Buffer.from(ch ?? "", "utf8");
    for (const b of charBytes) {
      bytes.push(b);
    }
  }
  return Buffer.from(bytes).toString("utf8");
}

export function normalizeRepoPath(
  rawPath: string,
): { readonly ok: true; readonly path: string } | { readonly ok: false } {
  const withoutTimestamp = rawPath.split("\t", 1)[0] ?? "";
  const unquoted = unquoteGitPath(withoutTimestamp).normalize("NFC");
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

function readQuotedToken(text: string, start: number): { token: string; end: number } | null {
  if (text[start] !== '"') return null;
  let i = start + 1;
  while (i < text.length) {
    if (text[i] === "\\") {
      i += 2;
      continue;
    }
    if (text[i] === '"') {
      return { token: text.slice(start, i + 1), end: i + 1 };
    }
    i += 1;
  }
  return null;
}

function parseDiffGitHeader(line: string): { oldPath: string; newPath: string } | null {
  const prefix = "diff --git ";
  if (!line.startsWith(prefix)) return null;
  const rest = line.slice(prefix.length).trim();
  if (rest.length === 0) return null;

  if (rest.startsWith('"')) {
    const first = readQuotedToken(rest, 0);
    if (!first) return null;
    let idx = first.end;
    while (idx < rest.length && rest[idx] === " ") idx += 1;
    if (idx >= rest.length) return null;
    if (rest[idx] === '"') {
      const second = readQuotedToken(rest, idx);
      if (!second) return null;
      return { oldPath: first.token, newPath: second.token };
    }
    return { oldPath: first.token, newPath: rest.slice(idx) };
  }

  const candidates: Array<{ oldPath: string; newPath: string }> = [];
  let searchFrom = 0;
  while (searchFrom < rest.length) {
    const sepIdx = rest.indexOf(" b/", searchFrom);
    if (sepIdx === -1) break;
    const oldPath = rest.slice(0, sepIdx);
    const newPath = rest.slice(sepIdx + 1);
    if (oldPath.length > 0 && newPath.length > 0) {
      if (oldPath.startsWith("a/") && oldPath.slice(2) === newPath.slice(2)) {
        return { oldPath, newPath };
      }
      candidates.push({ oldPath, newPath });
    }
    searchFrom = sepIdx + 3;
  }

  if (candidates.length > 0 && candidates[0]) {
    return candidates[0];
  }

  const spaceIdx = rest.indexOf(" ");
  if (spaceIdx > 0 && spaceIdx < rest.length - 1) {
    return { oldPath: rest.slice(0, spaceIdx), newPath: rest.slice(spaceIdx + 1).trim() };
  }
  return null;
}

export function parseUnifiedDiff(unifiedDiff: string): ParsedUnifiedDiff {
  const files: ParsedDiffFile[] = [];
  const issues: DiffParseIssue[] = [];
  let current: ParsedDiffFile | null = null;
  let currentNewLine = 0;
  let oldRemaining = 0;
  let newRemaining = 0;
  let hunkContext: string[] = [];

  const lines = unifiedDiff.split(/\r?\n/);
  for (const rawLine of lines) {
    if (oldRemaining > 0 || newRemaining > 0) {
      if (rawLine.startsWith("+")) {
        if (current) {
          current.addedLines.push({
            line: currentNewLine,
            content: rawLine.slice(1),
            contextBefore: [...hunkContext],
          });
        }
        hunkContext.push(rawLine.slice(1));
        if (hunkContext.length > 16) hunkContext.shift();
        currentNewLine += 1;
        newRemaining = Math.max(0, newRemaining - 1);
        continue;
      }
      if (rawLine.startsWith("-")) {
        oldRemaining = Math.max(0, oldRemaining - 1);
        continue;
      }
      if (rawLine.startsWith(" ")) {
        hunkContext.push(rawLine.slice(1));
        if (hunkContext.length > 16) hunkContext.shift();
        currentNewLine += 1;
        oldRemaining = Math.max(0, oldRemaining - 1);
        newRemaining = Math.max(0, newRemaining - 1);
        continue;
      }
      if (rawLine.startsWith("\\")) {
        continue;
      }
      oldRemaining = 0;
      newRemaining = 0;
    }

    if (rawLine.startsWith("diff --git ")) {
      currentNewLine = 0;
      oldRemaining = 0;
      newRemaining = 0;
      hunkContext = [];
      const header = parseDiffGitHeader(rawLine);
      if (!header) {
        current = null;
        issues.push({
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
        issues.push({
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
        symlink: false,
        modeChangedToSymlink: false,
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
      if (current) {
        current.added = true;
        if (rawLine.trim().endsWith("120000")) current.symlink = true;
      }
      continue;
    }
    if (rawLine.startsWith("new mode ")) {
      if (current && rawLine.trim().endsWith("120000")) {
        current.symlink = true;
        current.modeChangedToSymlink = true;
      }
      continue;
    }
    if (rawLine.startsWith("rename from ")) {
      const raw = rawLine.slice("rename from ".length);
      const norm = normalizeRepoPath(raw);
      if (!norm.ok) {
        issues.push({
          ruleId: "invalid_diff_path",
          file: raw.trim(),
          line: 1,
          message: "Diff rename from contains invalid or traversing path",
        });
        continue;
      }
      if (current) {
        current.previousPath = norm.path;
        current.renamed = true;
      }
      continue;
    }
    if (rawLine.startsWith("rename to ")) {
      const raw = rawLine.slice("rename to ".length);
      const norm = normalizeRepoPath(raw);
      if (!norm.ok) {
        issues.push({
          ruleId: "invalid_diff_path",
          file: raw.trim(),
          line: 1,
          message: "Diff rename to contains invalid or traversing path",
        });
        continue;
      }
      if (current) {
        current.path = norm.path;
        current.renamed = true;
      }
      continue;
    }
    if (rawLine.startsWith("--- ")) {
      const target = rawLine.slice(4).trim();
      if (target === "/dev/null") {
        if (current) current.added = true;
        continue;
      }
      const norm = normalizeRepoPath(target);
      if (!norm.ok) {
        issues.push({
          ruleId: "invalid_diff_path",
          file: target,
          line: 1,
          message: "Diff --- header contains invalid or traversing path",
        });
        continue;
      }
      if (!current) {
        current = {
          path: norm.path,
          deleted: false,
          added: false,
          renamed: false,
          symlink: false,
          modeChangedToSymlink: false,
          addedLines: [],
        };
        files.push(current);
      } else if (current.deleted || current.renamed) {
        current.previousPath = norm.path;
        if (current.deleted) current.path = norm.path;
      } else {
        current.path = norm.path;
      }
      continue;
    }
    if (rawLine.startsWith("+++ ")) {
      const target = rawLine.slice(4).trim();
      if (target === "/dev/null") {
        if (current) current.deleted = true;
        continue;
      }
      const norm = normalizeRepoPath(target);
      if (!norm.ok) {
        issues.push({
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
          symlink: false,
          modeChangedToSymlink: false,
          addedLines: [],
        };
        files.push(current);
      } else {
        current.path = norm.path;
      }
      continue;
    }

    const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(rawLine);
    if (hunk) {
      oldRemaining = hunk[2] !== undefined ? Number(hunk[2]) : 1;
      currentNewLine = Number(hunk[3]);
      newRemaining = hunk[4] !== undefined ? Number(hunk[4]) : 1;
      hunkContext = [];
    }
  }

  if (unifiedDiff.trim().length > 0 && files.length === 0 && issues.length === 0) {
    issues.push({
      ruleId: "invalid_diff_format",
      file: "<diff>",
      line: 1,
      message: "Non-empty unifiedDiff contains no valid diff headers",
    });
  }

  return { files, issues };
}
