import { randomBytes } from "node:crypto";
import { type Dirent, existsSync } from "node:fs";
import { lstat, mkdir, readdir, readFile, realpath, rename, rm, writeFile } from "node:fs/promises";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { git, gitText } from "../git/exec";
import { withCommonDirLock } from "./repo-lock";

export const MAX_PENDING_PRUNES = 256;
const homeLocks = new Map<string, Promise<void>>();
const entryRecordGen = new Map<string, number>();

export interface PendingPruneEntry {
  readonly repo: string;
  readonly target?: string;
}

function entryKey(repo: string, target?: string): string {
  return `${resolve(repo)}\0${target ? resolve(target) : ""}`;
}

function genKey(home: string, repo: string, target?: string): string {
  return `${resolve(home)}\0${entryKey(repo, target)}`;
}

export async function canonicalWorktreePath(path: string): Promise<string> {
  const abs = resolve(path);
  const direct = await realpath(abs).catch(() => null);
  if (direct !== null) {
    return process.platform === "win32" ? direct.toLowerCase() : direct;
  }
  const missingSegments: string[] = [];
  let cursor = abs;
  while (true) {
    const parent = dirname(cursor);
    if (parent === cursor) break;
    missingSegments.unshift(basename(cursor));
    cursor = parent;
    const realParent = await realpath(cursor).catch(() => null);
    if (realParent !== null) {
      const joined = join(realParent, ...missingSegments);
      return process.platform === "win32" ? joined.toLowerCase() : joined;
    }
  }
  return process.platform === "win32" ? abs.toLowerCase() : abs;
}

export async function pruneSingleWorktreeMetadata(
  repo: string,
  targetPath: string,
  opts: { force?: boolean; log?: (message: string) => void } = {},
): Promise<void> {
  const rawCommonDir = (await gitText(repo, ["rev-parse", "--git-common-dir"])).trim();
  if (!rawCommonDir) return;
  const resolvedCommon = isAbsolute(rawCommonDir) ? rawCommonDir : resolve(repo, rawCommonDir);
  const commonDir = await realpath(resolvedCommon).catch(() => resolvedCommon);
  const worktreesDir = join(commonDir, "worktrees");
  const worktreesStat = await lstat(worktreesDir).catch((error) => {
    if ((error as NodeJS.ErrnoException | null)?.code === "ENOENT") return null;
    throw error;
  });
  if (!worktreesStat) return;
  if (worktreesStat.isSymbolicLink() || !worktreesStat.isDirectory()) {
    throw new Error(
      `Refusing to prune non-directory or symlinked worktrees directory: ${worktreesDir}`,
    );
  }
  let entries: Dirent[];
  try {
    entries = await readdir(worktreesDir, { withFileTypes: true });
  } catch (error) {
    if ((error as NodeJS.ErrnoException | null)?.code === "ENOENT") return;
    throw error;
  }
  const canonicalTarget = await canonicalWorktreePath(targetPath);
  for (const entry of entries) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) continue;
    const entryDir = join(worktreesDir, entry.name);
    const entryStat = await lstat(entryDir).catch(() => null);
    if (!entryStat || entryStat.isSymbolicLink() || !entryStat.isDirectory()) continue;
    const gitdirFile = join(entryDir, "gitdir");
    const gitdirStat = await lstat(gitdirFile).catch(() => null);
    if (!gitdirStat || gitdirStat.isSymbolicLink() || !gitdirStat.isFile()) continue;
    const rawGitdir = (await readFile(gitdirFile, "utf8")).trim();
    if (!rawGitdir) continue;
    const resolvedGitdir = isAbsolute(rawGitdir) ? rawGitdir : resolve(entryDir, rawGitdir);
    const linkedWorktreePath =
      basename(resolvedGitdir) === ".git" ? dirname(resolvedGitdir) : resolvedGitdir;
    const canonicalEntry = await canonicalWorktreePath(linkedWorktreePath);
    if (canonicalEntry !== canonicalTarget) continue;
    const dotGitExists = await lstat(resolvedGitdir)
      .then(() => true)
      .catch(() => false);
    if (dotGitExists) continue;
    const lockedFile = join(entryDir, "locked");
    const lockedStat = await lstat(lockedFile).catch((error) => {
      if ((error as NodeJS.ErrnoException | null)?.code === "ENOENT") return null;
      throw error;
    });
    if (lockedStat !== null) {
      if (!opts.force) {
        opts.log?.(`worktree prune skipped locked metadata for ${targetPath} (${entryDir})`);
        continue;
      }
      await git(repo, ["worktree", "unlock", linkedWorktreePath]);
      const stillLocked = await lstat(lockedFile)
        .then(() => true)
        .catch((error) => (error as NodeJS.ErrnoException | null)?.code !== "ENOENT");
      if (stillLocked) {
        opts.log?.(
          `worktree prune skipped metadata for ${targetPath}; locked file remained after unlock`,
        );
        continue;
      }
    }
    await rm(entryDir, { recursive: true, force: true });
  }
}

export async function listRepoWorktrees(
  repo: string,
): Promise<{ path: string; locked: boolean }[]> {
  const out = await gitText(repo, ["worktree", "list", "--porcelain"]);
  const list: { path: string; locked: boolean }[] = [];
  for (const block of out.split(/\r?\n\r?\n/)) {
    const lines = block.split(/\r?\n/);
    if (!lines[0]?.startsWith("worktree ")) continue;
    const locked = lines.some((l) => l === "locked" || l.startsWith("locked "));
    list.push({ path: lines[0].slice("worktree ".length), locked });
  }
  return list;
}

export function pendingPruneGeneration(home: string, repo: string, target?: string): number {
  return entryRecordGen.get(genKey(home, repo, target)) ?? 0;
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

function parseEntry(item: unknown): PendingPruneEntry | null {
  if (typeof item === "string") {
    const trimmed = item.trim();
    return trimmed ? { repo: resolve(trimmed) } : null;
  }
  if (!item || typeof item !== "object") return null;
  const record = item as Record<string, unknown>;
  if (typeof record.repo !== "string" || !record.repo.trim()) return null;
  const repo = resolve(record.repo.trim());
  if (typeof record.target === "string" && record.target.trim()) {
    return { repo, target: resolve(record.target.trim()) };
  }
  return { repo };
}

async function quarantineCorruptFile(
  file: string,
  reason: string,
  log?: (message: string) => void,
): Promise<void> {
  const quarantine = `${file}.corrupt.${Date.now()}.${randomBytes(4).toString("hex")}`;
  try {
    await rename(file, quarantine);
    log?.(`pending-prunes corrupt (${reason}); quarantined to ${quarantine}`);
  } catch {
    await rm(file, { force: true }).catch(() => undefined);
    log?.(`pending-prunes corrupt (${reason}); reset file ${file}`);
  }
}

async function readPendingPruneEntriesUnlocked(
  home: string,
  log?: (message: string) => void,
): Promise<PendingPruneEntry[]> {
  const file = pendingPrunesFile(home);
  let raw: string;
  try {
    raw = await readFile(file, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException | null)?.code === "ENOENT") return [];
    throw error;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    await quarantineCorruptFile(file, error instanceof Error ? error.message : String(error), log);
    return [];
  }
  if (!Array.isArray(parsed)) {
    await quarantineCorruptFile(file, "expected a JSON array", log);
    return [];
  }
  const seen = new Set<string>();
  const out: PendingPruneEntry[] = [];
  for (const item of parsed) {
    const entry = parseEntry(item);
    if (!entry) continue;
    const key = entryKey(entry.repo, entry.target);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(entry);
  }
  if (out.length > MAX_PENDING_PRUNES) {
    out.splice(0, out.length - MAX_PENDING_PRUNES);
  }
  return out;
}

export async function readPendingPruneEntries(
  home: string,
  log?: (message: string) => void,
): Promise<PendingPruneEntry[]> {
  return withHomeLock(home, () => readPendingPruneEntriesUnlocked(home, log));
}

export async function readPendingPrunes(
  home: string,
  log?: (message: string) => void,
): Promise<string[]> {
  const entries = await readPendingPruneEntries(home, log);
  const seen = new Set<string>();
  const repos: string[] = [];
  for (const entry of entries) {
    if (seen.has(entry.repo)) continue;
    seen.add(entry.repo);
    repos.push(entry.repo);
  }
  return repos;
}

async function writePendingPrunesUnlocked(
  home: string,
  entries: PendingPruneEntry[],
): Promise<void> {
  const file = pendingPrunesFile(home);
  if (entries.length === 0) {
    await rm(file, { force: true });
    return;
  }
  await mkdir(dirname(file), { recursive: true });
  const suffix = randomBytes(4).toString("hex");
  const tmp = `${file}.${process.pid}.${suffix}.tmp`;
  await writeFile(tmp, `${JSON.stringify(entries.slice(-MAX_PENDING_PRUNES), null, 2)}\n`, {
    mode: 0o600,
  });
  try {
    await rename(tmp, file);
  } catch (error) {
    await rm(tmp, { force: true }).catch(() => undefined);
    throw error;
  }
}

export async function recordPendingPrune(
  home: string,
  repo: string,
  target?: string,
  log?: (message: string) => void,
): Promise<void> {
  const normalizedRepo = resolve(repo);
  const normalizedTarget = target ? resolve(target) : undefined;
  const entry: PendingPruneEntry = normalizedTarget
    ? { repo: normalizedRepo, target: normalizedTarget }
    : { repo: normalizedRepo };
  const targetKey = entryKey(entry.repo, entry.target);
  await withHomeLock(home, async () => {
    const key = genKey(home, entry.repo, entry.target);
    entryRecordGen.set(key, (entryRecordGen.get(key) ?? 0) + 1);
    if (entry.target) {
      const repoOnlyKey = genKey(home, entry.repo);
      entryRecordGen.set(repoOnlyKey, (entryRecordGen.get(repoOnlyKey) ?? 0) + 1);
    }
    const current = await readPendingPruneEntriesUnlocked(home, log);
    if (current.some((item) => entryKey(item.repo, item.target) === targetKey)) return;
    while (current.length >= MAX_PENDING_PRUNES) {
      const evicted = current.shift();
      if (evicted) {
        entryRecordGen.delete(genKey(home, evicted.repo, evicted.target));
        log?.(
          `pending-prunes capacity (${MAX_PENDING_PRUNES}) reached; evicted oldest entry for ${evicted.repo}`,
        );
      }
    }
    current.push(entry);
    await writePendingPrunesUnlocked(home, current);
  });
}

export async function clearPendingPrune(
  home: string,
  repo: string,
  expectedGen?: number,
  target?: string,
  log?: (message: string) => void,
): Promise<boolean> {
  const normalizedRepo = resolve(repo);
  const normalizedTarget = target ? resolve(target) : undefined;
  return withHomeLock(home, async () => {
    const key = genKey(home, normalizedRepo, normalizedTarget);
    const currentGen = entryRecordGen.get(key) ?? 0;
    if (expectedGen !== undefined && currentGen !== expectedGen) return false;
    const current = await readPendingPruneEntriesUnlocked(home, log);
    const next = current.filter((item) => {
      if (item.repo !== normalizedRepo) return true;
      if (normalizedTarget !== undefined) {
        return item.target !== undefined && item.target !== normalizedTarget;
      }
      return item.target !== undefined;
    });
    if (next.length === current.length) {
      entryRecordGen.delete(key);
      return false;
    }
    await writePendingPrunesUnlocked(home, next);
    entryRecordGen.delete(key);
    return true;
  });
}

export interface RetryPendingPrunesOptions {
  log?: (message: string) => void;
  runPrune?: (repo: string) => Promise<unknown>;
  listWorktrees?: (repo: string) => Promise<{ path: string; locked: boolean }[]>;
  skip?: readonly string[];
}

export async function retryPendingPrunes(
  home: string,
  opts: RetryPendingPrunesOptions = {},
): Promise<{ pruned: string[]; remaining: string[] }> {
  const snapshot = await withHomeLock(home, () => readPendingPruneEntriesUnlocked(home, opts.log));
  if (snapshot.length === 0) return { pruned: [], remaining: [] };

  const skipped = new Set((opts.skip ?? []).map((repo) => resolve(repo)));
  const prunedSet = new Set<string>();
  const removable = new Map<string, number>();
  const readWorktrees = opts.listWorktrees ?? listRepoWorktrees;

  const byRepo = new Map<string, PendingPruneEntry[]>();
  for (const entry of snapshot) {
    if (skipped.has(entry.repo)) continue;
    const bucket = byRepo.get(entry.repo) ?? [];
    bucket.push(entry);
    byRepo.set(entry.repo, bucket);
  }

  for (const [repo, entries] of byRepo.entries()) {
    const entriesWithGen = entries.map((entry) => ({
      entry,
      genBefore: entryRecordGen.get(genKey(home, entry.repo, entry.target)) ?? 0,
    }));
    if (!existsSync(repo)) {
      for (const { entry, genBefore } of entriesWithGen) {
        removable.set(entryKey(entry.repo, entry.target), genBefore);
      }
      continue;
    }
    try {
      if (opts.runPrune) {
        await opts.runPrune(repo);
      } else {
        const targets = entriesWithGen
          .map(({ entry }) => entry.target)
          .filter((target): target is string => target !== undefined);
        if (targets.length > 0) {
          await withCommonDirLock(repo, "worktree", async () => {
            for (const target of targets) {
              await pruneSingleWorktreeMetadata(repo, target, { log: opts.log });
            }
          });
        }
      }
      const needsListing = entriesWithGen.some(({ entry }) => entry.target !== undefined);
      let registeredPaths: Set<string> | null = null;
      if (needsListing) {
        const listed = await readWorktrees(repo);
        registeredPaths = new Set<string>();
        for (const wt of listed) {
          registeredPaths.add(await canonicalWorktreePath(wt.path));
        }
      }
      let clearedAny = false;
      for (const { entry, genBefore } of entriesWithGen) {
        if (entry.target && registeredPaths) {
          const targetCanon = await canonicalWorktreePath(entry.target);
          if (registeredPaths.has(targetCanon)) {
            opts.log?.(
              `worktree prune retry kept pending marker for ${entry.repo} (${entry.target} still registered)`,
            );
            continue;
          }
        } else if (!entry.target && !opts.runPrune) {
          opts.log?.(
            `worktree prune retry ignored and cleared legacy targetless pending prune entry for ${entry.repo}`,
          );
        }
        clearedAny = true;
        removable.set(entryKey(entry.repo, entry.target), genBefore);
      }
      if (clearedAny) prunedSet.add(repo);
    } catch (error) {
      opts.log?.(
        `worktree prune retry failed for ${repo}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  }

  const remainingEntries = await withHomeLock(home, async () => {
    const latest = await readPendingPruneEntriesUnlocked(home, opts.log);
    const evictedKeys: string[] = [];
    const nextRemaining = latest.filter((entry) => {
      const eKey = entryKey(entry.repo, entry.target);
      const genAtAttempt = removable.get(eKey);
      if (genAtAttempt === undefined) return true;
      const gKey = genKey(home, entry.repo, entry.target);
      const currentGen = entryRecordGen.get(gKey) ?? 0;
      if (currentGen !== genAtAttempt) return true;
      evictedKeys.push(gKey);
      return false;
    });
    if (nextRemaining.length !== latest.length) {
      await writePendingPrunesUnlocked(home, nextRemaining);
    }
    for (const key of evictedKeys) entryRecordGen.delete(key);
    return nextRemaining;
  });

  const remainingRepos: string[] = [];
  const seenRemaining = new Set<string>();
  for (const entry of remainingEntries) {
    if (seenRemaining.has(entry.repo)) continue;
    seenRemaining.add(entry.repo);
    remainingRepos.push(entry.repo);
  }
  return { pruned: [...prunedSet], remaining: remainingRepos };
}
