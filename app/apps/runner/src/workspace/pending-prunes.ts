import { randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { git } from "../git/exec";
import { withCommonDirLock } from "./repo-lock";

const MAX_PENDING_PRUNES = 256;
const homeLocks = new Map<string, Promise<void>>();
const repoRecordGen = new Map<string, number>();

function repoGenKey(home: string, repo: string): string {
  return `${resolve(home)}\0${resolve(repo)}`;
}

export function pendingPruneGeneration(home: string, repo: string): number {
  return repoRecordGen.get(repoGenKey(home, repo)) ?? 0;
}

async function withHomeLock<T>(home: string, task: () => Promise<T>): Promise<T> {
  const key = resolve(home);
  const prev = homeLocks.get(key) ?? Promise.resolve();
  let release!: () => void;
  const gate = new Promise<void>((resolveGate) => {
    release = resolveGate;
  });
  const next = prev.then(() => gate);
  homeLocks.set(key, next);
  await prev;
  try {
    return await task();
  } finally {
    release();
    if (homeLocks.get(key) === next) homeLocks.delete(key);
  }
}

export function pendingPrunesFile(home: string): string {
  return join(resolve(home), "wt", ".pending-prunes.json");
}

async function readPendingPrunesUnlocked(home: string): Promise<string[]> {
  let raw: string;
  try {
    raw = await readFile(pendingPrunesFile(home), "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException | null)?.code === "ENOENT") return [];
    throw error;
  }
  const parsed: unknown = JSON.parse(raw);
  if (!Array.isArray(parsed)) {
    throw new Error("Invalid pending-prunes file: expected a JSON array");
  }
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of parsed) {
    if (typeof item !== "string" || !item.trim()) continue;
    const normalized = resolve(item);
    if (seen.has(normalized)) continue;
    seen.add(normalized);
    out.push(normalized);
    if (out.length >= MAX_PENDING_PRUNES) break;
  }
  return out;
}

export async function readPendingPrunes(home: string): Promise<string[]> {
  return withHomeLock(home, () => readPendingPrunesUnlocked(home));
}

async function writePendingPrunesUnlocked(home: string, repos: string[]): Promise<void> {
  const file = pendingPrunesFile(home);
  if (repos.length === 0) {
    await rm(file, { force: true });
    return;
  }
  await mkdir(dirname(file), { recursive: true });
  const suffix = randomBytes(4).toString("hex");
  const tmp = `${file}.${process.pid}.${suffix}.tmp`;
  await writeFile(tmp, `${JSON.stringify(repos.slice(0, MAX_PENDING_PRUNES), null, 2)}\n`, {
    mode: 0o600,
  });
  try {
    await rename(tmp, file);
  } catch (error) {
    await rm(tmp, { force: true }).catch(() => undefined);
    throw error;
  }
}

export async function recordPendingPrune(home: string, repo: string): Promise<void> {
  const normalized = resolve(repo);
  await withHomeLock(home, async () => {
    const key = repoGenKey(home, normalized);
    repoRecordGen.set(key, (repoRecordGen.get(key) ?? 0) + 1);
    const current = await readPendingPrunesUnlocked(home);
    if (current.includes(normalized)) return;
    current.push(normalized);
    await writePendingPrunesUnlocked(home, current);
  });
}

export async function clearPendingPrune(
  home: string,
  repo: string,
  expectedGen?: number,
): Promise<boolean> {
  const normalized = resolve(repo);
  return withHomeLock(home, async () => {
    const key = repoGenKey(home, normalized);
    const currentGen = repoRecordGen.get(key) ?? 0;
    if (expectedGen !== undefined && currentGen !== expectedGen) return false;
    const current = await readPendingPrunesUnlocked(home);
    if (!current.includes(normalized)) {
      repoRecordGen.delete(key);
      return false;
    }
    await writePendingPrunesUnlocked(
      home,
      current.filter((item) => item !== normalized),
    );
    repoRecordGen.delete(key);
    return true;
  });
}

export interface RetryPendingPrunesOptions {
  log?: (message: string) => void;
  runPrune?: (repo: string) => Promise<unknown>;
  skip?: readonly string[];
}

export async function retryPendingPrunes(
  home: string,
  opts: RetryPendingPrunesOptions = {},
): Promise<{ pruned: string[]; remaining: string[] }> {
  const snapshot = await withHomeLock(home, () => readPendingPrunesUnlocked(home));
  if (snapshot.length === 0) return { pruned: [], remaining: [] };

  const skipped = new Set((opts.skip ?? []).map((repo) => resolve(repo)));
  const pruned: string[] = [];
  const removable = new Map<string, number>();
  const runPrune =
    opts.runPrune ??
    ((repo: string) => withCommonDirLock(repo, "worktree", () => git(repo, ["worktree", "prune"])));

  for (const repo of snapshot) {
    if (skipped.has(repo)) continue;
    const genBefore = repoRecordGen.get(repoGenKey(home, repo)) ?? 0;
    if (!existsSync(repo)) {
      removable.set(repo, genBefore);
      continue;
    }
    try {
      await runPrune(repo);
      pruned.push(repo);
      removable.set(repo, genBefore);
    } catch (error) {
      opts.log?.(
        `worktree prune retry failed for ${repo}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  }

  const remaining = await withHomeLock(home, async () => {
    const latest = await readPendingPrunesUnlocked(home);
    const evictedKeys: string[] = [];
    const nextRemaining = latest.filter((repo) => {
      const genAtAttempt = removable.get(repo);
      if (genAtAttempt === undefined) return true;
      const key = repoGenKey(home, repo);
      const currentGen = repoRecordGen.get(key) ?? 0;
      if (currentGen !== genAtAttempt) return true;
      evictedKeys.push(key);
      return false;
    });
    if (nextRemaining.length !== latest.length) {
      await writePendingPrunesUnlocked(home, nextRemaining);
    }
    for (const key of evictedKeys) repoRecordGen.delete(key);
    return nextRemaining;
  });

  return { pruned, remaining };
}
