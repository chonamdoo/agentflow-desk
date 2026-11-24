import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { DiffFileStat } from "@codeden/contracts";
import { git, gitOutLine, gitText, splitNul } from "./exec";

const STATUS: Record<string, DiffFileStat["status"]> = {
  A: "added",
  M: "modified",
  D: "deleted",
  R: "renamed",
  C: "copied",
  T: "type_changed",
};

interface NameStatus {
  status: DiffFileStat["status"];
  path: string;
  oldPath?: string;
}

/** Parse `git diff --name-status -z` output. */
export function parseNameStatus(out: Buffer | string): NameStatus[] {
  const fields = splitNul(out);
  const result: NameStatus[] = [];
  for (let i = 0; i < fields.length; ) {
    const code = fields[i++] ?? "";
    const status = STATUS[code[0] ?? ""] ?? "modified";
    if (status === "renamed" || status === "copied") {
      const oldPath = fields[i++] ?? "";
      const path = fields[i++] ?? "";
      result.push({ status, path, oldPath });
    } else {
      result.push({ status, path: fields[i++] ?? "" });
    }
  }
  return result;
}

interface NumStat {
  path: string;
  additions: number;
  deletions: number;
  binary: boolean;
}

/** Parse `git diff --numstat -z` output (renames use `\0old\0new` after an empty path). */
export function parseNumStat(out: Buffer | string): NumStat[] {
  const fields = splitNul(out);
  const result: NumStat[] = [];
  for (let i = 0; i < fields.length; ) {
    const head = fields[i++] ?? "";
    const [add = "0", del = "0", inlinePath = ""] = head.split("\t");
    let path = inlinePath;
    if (path === "") {
      i++; // old path
      path = fields[i++] ?? "";
    }
    const binary = add === "-" && del === "-";
    result.push({
      path,
      additions: binary ? 0 : Number(add),
      deletions: binary ? 0 : Number(del),
      binary,
    });
  }
  return result;
}

const DIFF_FLAGS = ["--no-color", "--no-ext-diff", "-M", "--full-index"];

function buildFileStats(namesOut: Buffer, numsOut: Buffer): DiffFileStat[] {
  const stats = new Map(parseNumStat(numsOut).map((s) => [s.path, s]));
  return parseNameStatus(namesOut).map((entry): DiffFileStat => {
    const stat = stats.get(entry.path);
    return {
      path: entry.path,
      ...(entry.oldPath ? { oldPath: entry.oldPath } : {}),
      status: entry.status,
      additions: stat?.additions ?? 0,
      deletions: stat?.deletions ?? 0,
      binary: stat?.binary ?? false,
    };
  });
}

function joinPatches(first: string, second: string): string {
  if (!first) return second;
  if (!second) return first;
  return first.endsWith("\n") ? `${first}${second}` : `${first}\n${second}`;
}

export async function mergeBase(
  cwd: string,
  left: string,
  right: string,
  sessionId?: string,
): Promise<string | null> {
  try {
    const base = await gitText(cwd, ["merge-base", left, right], { sessionId });
    return base || null;
  } catch {
    return null;
  }
}

async function resolveBaseRef(cwd: string, ref: string, sessionId?: string): Promise<string> {
  const idx = ref.indexOf("...");
  if (idx <= 0 || idx !== ref.lastIndexOf("...")) return ref;
  const left = ref.slice(0, idx);
  const right = ref.slice(idx + 3);
  if (!left || !right) return ref;
  return (await mergeBase(cwd, left, right, sessionId)) ?? ref;
}

/**
 * Unified diff and per-file stats between two tree-ish objects. Never reads or writes the
 * index or working tree.
 */
export async function diffTrees(
  cwd: string,
  from: string,
  to: string,
  paths: string[] = [],
  sessionId?: string,
): Promise<{ diff: string; files: DiffFileStat[] }> {
  const spec = paths.length > 0 ? ["--", ...paths] : [];
  const resolvedFrom = await resolveBaseRef(cwd, from, sessionId);
  const [patch, names, nums] = await Promise.all([
    git(cwd, ["diff", ...DIFF_FLAGS, resolvedFrom, to, ...spec], {
      timeoutMs: 120_000,
      sessionId,
    }),
    git(cwd, ["diff", "--name-status", "-z", "-M", resolvedFrom, to, ...spec], { sessionId }),
    git(cwd, ["diff", "--numstat", "-z", "-M", resolvedFrom, to, ...spec], { sessionId }),
  ]);
  return {
    diff: patch.stdout.toString("utf8"),
    files: buildFileStats(names.stdout, nums.stdout),
  };
}

export interface DiffWorkingTreeOptions {
  paths?: string[];
  sessionId?: string;
  fallbackSnapshot?: () => Promise<string>;
}

async function diffUntrackedFiles(
  top: string,
  untracked: string[],
  sessionId?: string,
): Promise<{ diff: string; files: DiffFileStat[] }> {
  const tmpDir = await mkdtemp(join(tmpdir(), "codeden-untracked-"));
  const tmpIndex = join(tmpDir, "index");
  try {
    const env = { GIT_INDEX_FILE: tmpIndex, TMPDIR: tmpDir, GIT_LITERAL_PATHSPECS: "1" };
    await git(top, ["add", "-N", "--pathspec-from-file=-", "--pathspec-file-nul"], {
      env,
      input: `${untracked.join("\0")}\0`,
      timeoutMs: 120_000,
      sessionId,
    });
    const [patch, names, nums] = await Promise.all([
      git(top, ["diff", "--no-color", "--no-ext-diff", "--full-index"], {
        env,
        timeoutMs: 120_000,
        sessionId,
      }),
      git(top, ["diff", "--name-status", "-z"], { env, sessionId }),
      git(top, ["diff", "--numstat", "-z"], { env, sessionId }),
    ]);
    return {
      diff: patch.stdout.toString("utf8"),
      files: buildFileStats(names.stdout, nums.stdout),
    };
  } finally {
    await rm(tmpDir, { recursive: true, force: true });
  }
}

export async function diffWorkingTree(
  cwd: string,
  from: string,
  opts: DiffWorkingTreeOptions = {},
): Promise<{ diff: string; files: DiffFileStat[] }> {
  const paths = opts.paths ?? [];
  const top = resolve(
    await gitOutLine(cwd, ["rev-parse", "--show-toplevel"], { sessionId: opts.sessionId }),
  );
  const spec = paths.length > 0 ? ["--", ...paths] : [];
  const resolvedFrom = await resolveBaseRef(top, from, opts.sessionId);
  const [patch, names, nums, untrackedOut] = await Promise.all([
    git(top, ["diff", ...DIFF_FLAGS, resolvedFrom, ...spec], {
      timeoutMs: 120_000,
      sessionId: opts.sessionId,
    }),
    git(top, ["diff", "--name-status", "-z", "-M", resolvedFrom, ...spec], {
      sessionId: opts.sessionId,
    }),
    git(top, ["diff", "--numstat", "-z", "-M", resolvedFrom, ...spec], {
      sessionId: opts.sessionId,
    }),
    git(top, ["ls-files", "--others", "--exclude-standard", "-z", ...spec], {
      sessionId: opts.sessionId,
    }),
  ]);
  const trackedFiles = buildFileStats(names.stdout, nums.stdout);
  const trackedDiff = patch.stdout.toString("utf8");
  const untracked = splitNul(untrackedOut.stdout);
  if (untracked.length === 0) {
    return { diff: trackedDiff, files: trackedFiles };
  }
  const trackedPaths = new Set(trackedFiles.map((file) => file.path));
  const overlapsTracked = untracked.some((file) => trackedPaths.has(file));
  if (overlapsTracked && opts.fallbackSnapshot) {
    return diffTrees(top, resolvedFrom, await opts.fallbackSnapshot(), paths, opts.sessionId);
  }
  const cleanUntracked = untracked.filter((file) => !trackedPaths.has(file));
  if (cleanUntracked.length === 0) {
    return { diff: trackedDiff, files: trackedFiles };
  }
  const added = await diffUntrackedFiles(top, cleanUntracked, opts.sessionId);
  return {
    diff: joinPatches(trackedDiff, added.diff),
    files: [...trackedFiles, ...added.files],
  };
}
