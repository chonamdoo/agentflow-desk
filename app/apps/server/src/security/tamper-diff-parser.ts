export interface ParsedAddedLine {
  readonly line: number;
  readonly content: string;
  readonly contextBefore: readonly string[];
}

export interface ParsedHunkEvent {
  readonly kind: "hunk_start" | "context" | "added" | "removed";
  readonly line: number;
  readonly content: string;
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
  removedLines: string[];
  hunkLines: string[];
  hunkEvents: ParsedHunkEvent[];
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

const SINGLE_CHAR_ESCAPES: Readonly<Record<string, number>> = {
  '"': 0x22,
  "\\": 0x5c,
  t: 0x09,
  n: 0x0a,
  r: 0x0d,
  b: 0x08,
  f: 0x0c,
  v: 0x0b,
  a: 0x07,
};

export function basenameOf(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx >= 0 ? filePath.slice(idx + 1) : filePath;
}

export function dirnameOf(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx >= 0 ? filePath.slice(0, idx) : "";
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
      const next = inner[i + 1] ?? "";
      if (isOctalDigit(next) && isOctalDigit(inner[i + 2]) && isOctalDigit(inner[i + 3])) {
        bytes.push(Number.parseInt(inner.slice(i + 1, i + 4), 8) & 0xff);
        i += 3;
        continue;
      }
      const mapped = SINGLE_CHAR_ESCAPES[next];
      if (mapped !== undefined) {
        bytes.push(mapped);
        i += 1;
        continue;
      }
    }
    for (const b of Buffer.from(ch ?? "", "utf8")) bytes.push(b);
  }
  return Buffer.from(bytes).toString("utf8");
}

export function normalizeRepoPath(
  rawPath: string,
  stripDiffPrefix = true,
): { readonly ok: true; readonly path: string } | { readonly ok: false } {
  const withoutTimestamp = rawPath.split("\t", 1)[0] ?? "";
  const unquoted = unquoteGitPath(withoutTimestamp).normalize("NFC");
  if (unquoted.length === 0 || hasControlChars(unquoted)) return { ok: false };
  const slashed = unquoted.replaceAll("\\", "/");
  const stripped =
    stripDiffPrefix && (slashed.startsWith("a/") || slashed.startsWith("b/"))
      ? slashed.slice(2)
      : slashed;
  const stack: string[] = [];
  for (const part of stripped.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (stack.length === 0) return { ok: false };
      stack.pop();
      continue;
    }
    stack.push(part);
  }
  if (stack.length === 0 || unquoted.startsWith("/") || /^[A-Za-z]:\//.test(slashed)) {
    return { ok: false };
  }
  return { ok: true, path: stack.join("/") };
}

function readQuotedToken(text: string, start: number): { token: string; nextIndex: number } | null {
  let i = start + 1;
  while (i < text.length) {
    if (text[i] === "\\") {
      i += 2;
      continue;
    }
    if (text[i] === '"') return { token: text.slice(start, i + 1), nextIndex: i + 1 };
    i += 1;
  }
  return null;
}

export function parseDiffGitHeader(line: string): { oldPath: string; newPath: string } | null {
  const rest = line.slice("diff --git ".length).trim();
  if (rest.length === 0) return null;
  if (rest.startsWith('"')) {
    const first = readQuotedToken(rest, 0);
    if (!first) return null;
    const after = rest.slice(first.nextIndex).trimStart();
    if (after.length === 0) return null;
    if (after.startsWith('"')) {
      const second = readQuotedToken(after, 0);
      if (!second || after.slice(second.nextIndex).trim().length > 0) return null;
      return { oldPath: first.token, newPath: second.token };
    }
    return { oldPath: first.token, newPath: after };
  }
  const quotedSecondIdx = rest.indexOf(' "b/');
  if (quotedSecondIdx > 0) {
    const second = readQuotedToken(rest, quotedSecondIdx + 1);
    if (second && rest.slice(second.nextIndex).trim().length === 0) {
      return { oldPath: rest.slice(0, quotedSecondIdx), newPath: second.token };
    }
  }
  const splitMatches = [...rest.matchAll(/ (b\/)/g)];
  if (splitMatches.length === 1 && splitMatches[0]?.index !== undefined) {
    const idx = splitMatches[0].index;
    return { oldPath: rest.slice(0, idx), newPath: rest.slice(idx + 1) };
  }
  for (const m of splitMatches) {
    if (m.index === undefined) continue;
    const left = rest.slice(0, m.index);
    const right = rest.slice(m.index + 1);
    if (left.startsWith("a/") && left.slice(2) === right.slice(2)) {
      return { oldPath: left, newPath: right };
    }
  }
  const parts = rest.split(/\s+/);
  return parts.length === 2 && parts[0] && parts[1]
    ? { oldPath: parts[0], newPath: parts[1] }
    : null;
}

function newFileRecord(path: string, previousPath?: string, renamed = false): ParsedDiffFile {
  return {
    path,
    previousPath,
    deleted: false,
    added: false,
    renamed,
    symlink: false,
    modeChangedToSymlink: false,
    addedLines: [],
    removedLines: [],
    hunkLines: [],
    hunkEvents: [],
  };
}

export function parseUnifiedDiff(unifiedDiff: string): ParsedUnifiedDiff {
  const files: ParsedDiffFile[] = [];
  const issues: DiffParseIssue[] = [];
  let current: ParsedDiffFile | null = null;
  let currentNewLine = 0;
  let oldRemaining = 0;
  let newRemaining = 0;
  let sawHunk = false;
  let hunkContext: string[] = [];

  const pushContext = (text: string) => {
    hunkContext.push(text);
    if (hunkContext.length > 16) hunkContext.shift();
  };
  const fail = (ruleId: DiffParseIssue["ruleId"], file: string, line: number, message: string) => {
    issues.push({ ruleId, file, line, message });
  };

  for (const rawLine of unifiedDiff.split(/\r?\n/)) {
    if (oldRemaining > 0 || newRemaining > 0) {
      if (rawLine.startsWith("diff --git ")) {
        fail(
          "invalid_diff_format",
          current?.path ?? "<diff>",
          currentNewLine || 1,
          "Truncated diff hunk encountered before next file header",
        );
        oldRemaining = 0;
        newRemaining = 0;
      } else if (rawLine.startsWith("+")) {
        const text = rawLine.slice(1);
        if (current) {
          current.addedLines.push({
            line: currentNewLine,
            content: text,
            contextBefore: [...hunkContext],
          });
          current.hunkLines.push(text);
          current.hunkEvents.push({ kind: "added", line: currentNewLine, content: text });
        }
        pushContext(text);
        currentNewLine += 1;
        newRemaining = Math.max(0, newRemaining - 1);
        continue;
      } else if (rawLine.startsWith("-")) {
        const text = rawLine.slice(1);
        if (current) {
          current.removedLines.push(text);
          current.hunkLines.push(text);
          current.hunkEvents.push({ kind: "removed", line: currentNewLine || 1, content: text });
        }
        oldRemaining = Math.max(0, oldRemaining - 1);
        continue;
      } else if (rawLine.startsWith(" ") || rawLine === "") {
        const text = rawLine.startsWith(" ") ? rawLine.slice(1) : "";
        if (current) {
          current.hunkLines.push(text);
          current.hunkEvents.push({ kind: "context", line: currentNewLine, content: text });
        }
        pushContext(text);
        currentNewLine += 1;
        oldRemaining = Math.max(0, oldRemaining - 1);
        newRemaining = Math.max(0, newRemaining - 1);
        continue;
      } else if (rawLine.startsWith("\\")) {
        continue;
      } else {
        fail(
          "invalid_diff_format",
          current?.path ?? "<diff>",
          currentNewLine || 1,
          "Unexpected line inside diff hunk",
        );
        oldRemaining = 0;
        newRemaining = 0;
      }
    }

    if (rawLine.startsWith("diff --git ")) {
      currentNewLine = 0;
      sawHunk = false;
      hunkContext = [];
      const header = parseDiffGitHeader(rawLine);
      if (!header) {
        current = null;
        fail("invalid_diff_path", "<diff>", 1, "Malformed diff --git header");
        continue;
      }
      const oldNorm = normalizeRepoPath(header.oldPath, true);
      const newNorm = normalizeRepoPath(header.newPath, true);
      if (!oldNorm.ok || !newNorm.ok) {
        current = null;
        fail(
          "invalid_diff_path",
          header.newPath,
          1,
          "Diff header contains invalid or traversing path",
        );
        continue;
      }
      current = newFileRecord(
        newNorm.path,
        oldNorm.path !== newNorm.path ? oldNorm.path : undefined,
        oldNorm.path !== newNorm.path,
      );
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
    if (rawLine.startsWith("index ")) {
      if (current && rawLine.trim().endsWith(" 120000")) current.symlink = true;
      continue;
    }
    if (rawLine.startsWith("rename from ") || rawLine.startsWith("rename to ")) {
      const isFrom = rawLine.startsWith("rename from ");
      const raw = rawLine.slice(isFrom ? 12 : 10);
      const norm = normalizeRepoPath(raw, false);
      if (!norm.ok) {
        fail(
          "invalid_diff_path",
          raw.trim(),
          1,
          `Diff ${isFrom ? "rename from" : "rename to"} contains invalid or traversing path`,
        );
        continue;
      }
      if (current) {
        if (isFrom) current.previousPath = norm.path;
        else current.path = norm.path;
        current.renamed = true;
      }
      continue;
    }
    if (rawLine.startsWith("--- ") || rawLine.startsWith("+++ ")) {
      const isPlus = rawLine.startsWith("+++ ");
      const target = rawLine.slice(4).trim();
      if (target === "/dev/null") {
        if (current) {
          if (isPlus) current.deleted = true;
          else current.added = true;
        }
        continue;
      }
      const norm = normalizeRepoPath(target, true);
      if (!norm.ok) {
        fail(
          "invalid_diff_path",
          target,
          1,
          `Diff ${isPlus ? "+++" : "---"} header contains invalid or traversing path`,
        );
        if (isPlus) current = null;
        continue;
      }
      if (!current) {
        current = newFileRecord(norm.path);
        files.push(current);
      } else if (!isPlus && (current.deleted || current.renamed)) {
        current.previousPath = norm.path;
        if (current.deleted) current.path = norm.path;
      } else {
        current.path = norm.path;
      }
      continue;
    }
    if (rawLine.startsWith("@@@ ")) {
      fail(
        "invalid_diff_format",
        current?.path ?? "<diff>",
        1,
        "Combined diff format (@@@) is not permitted by tamper gate",
      );
      continue;
    }

    const hunk = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(rawLine);
    if (hunk) {
      oldRemaining = hunk[2] !== undefined ? Number(hunk[2]) : 1;
      currentNewLine = Number(hunk[3]);
      newRemaining = hunk[4] !== undefined ? Number(hunk[4]) : 1;
      sawHunk = true;
      hunkContext = [];
      if (current) {
        current.hunkEvents.push({ kind: "hunk_start", line: currentNewLine, content: rawLine });
      }
      continue;
    }

    if (sawHunk && rawLine.startsWith("+") && !rawLine.startsWith("+++ ")) {
      fail(
        "invalid_diff_format",
        current?.path ?? "<diff>",
        currentNewLine || 1,
        "Added line outside declared hunk line count",
      );
      if (current) {
        const text = rawLine.slice(1);
        current.addedLines.push({
          line: currentNewLine || 1,
          content: text,
          contextBefore: [...hunkContext],
        });
        current.hunkEvents.push({ kind: "added", line: currentNewLine || 1, content: text });
      }
      currentNewLine += 1;
    }
  }

  if (unifiedDiff.trim().length > 0 && files.length === 0 && issues.length === 0) {
    fail(
      "invalid_diff_format",
      "<diff>",
      1,
      "Non-empty unifiedDiff contains no valid diff headers",
    );
  }

  return { files, issues };
}
