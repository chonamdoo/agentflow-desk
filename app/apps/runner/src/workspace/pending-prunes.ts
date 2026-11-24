import { existsSync } from "node:fs";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { git } from "../git/exec";

const MAX_PENDING_PRUNES = 256;

export function pendingPrunesFile(home: string): string {
  return join(resolve(home), "wt", ".pending-prunes.json");
}

export async function readPendingPrunes(home: string): Promise<string[]> {
  try {
    const raw = await readFile(pendingPrunesFile(home), "utf8");
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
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
  } catch {
    return [];
  }
}

async function writePendingPrunes(home: string, repos: string[]): Promise<void> {
  const file = pendingPrunesFile(home);
  if (repos.length === 0) {
    await rm(file, { force: true }).catch(() => undefined);
    return;
  }
  await mkdir(dirname(file), { recursive: true });
  const tmp = `${file}.${process.pid}.${Date.now().toString(36)}.tmp`;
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
  const current = await readPendingPrunes(home);
  if (current.includes(normalized)) return;
  current.push(normalized);
  await writePendingPrunes(home, current).catch(() => undefined);
}

export async function clearPendingPrune(home: string, repo: string): Promise<void> {
  const normalized = resolve(repo);
  const current = await readPendingPrunes(home);
  if (!current.includes(normalized)) return;
  await writePendingPrunes(
    home,
    current.filter((item) => item !== normalized),
  ).catch(() => undefined);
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
  if (!existsSync(pendingPrunesFile(home))) return { pruned: [], remaining: [] };
  const pending = await readPendingPrunes(home);
  if (pending.length === 0) return { pruned: [], remaining: [] };
  const skipped = new Set((opts.skip ?? []).map((repo) => resolve(repo)));
  const pruned: string[] = [];
  const remaining: string[] = [];
  const runPrune = opts.runPrune ?? ((repo: string) => git(repo, ["worktree", "prune"]));
  for (const repo of pending) {
    if (skipped.has(repo)) {
      remaining.push(repo);
      continue;
    }
    if (!existsSync(repo)) continue;
    try {
      await runPrune(repo);
      pruned.push(repo);
    } catch (error) {
      remaining.push(repo);
      opts.log?.(
        `worktree prune retry failed for ${repo}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  }
  await writePendingPrunes(home, remaining).catch(() => undefined);
  return { pruned, remaining };
}
