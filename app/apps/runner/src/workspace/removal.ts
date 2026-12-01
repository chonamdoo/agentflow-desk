import { lstat } from "node:fs/promises";
import { resolve } from "node:path";
import type { RunnerCommandOf, RunnerCommandResult } from "@codeden/contracts";
import { CommandError } from "../errors";
import { git } from "../git/exec";
import { currentBranch } from "../git/ops";
import { isInside } from "../util/paths";
import {
  canonicalWorktreePath,
  clearPendingPrune,
  listRepoWorktrees,
  pendingPruneGeneration,
  pruneSingleWorktreeMetadata,
  recordPendingPrune,
  retryPendingPrunes,
} from "./pending-prunes";
import { withCommonDirLock } from "./repo-lock";
import { discardFolder, isManagedWorktreePath } from "./trash";

/**
 * Where a worktree path stands:
 * - `missing`: nothing is there.
 * - `registered`: a linked worktree of the repository (a `.git` file, listed by git).
 * - `orphan`: a folder without `.git`, such as what an interrupted removal leaves behind.
 * - `foreign`: something git-managed that isn't a linked worktree of this repository (the
 *   repository itself, another clone, a worktree of another repository). Never removed.
 */
export type WorktreeState = "missing" | "registered" | "orphan" | "foreign";

export interface WorktreeInfo {
  state: WorktreeState;
  /** Listed by `git worktree list` (also when its folder is gone or half-deleted). */
  registered: boolean;
  /** Locked with `git worktree lock`. */
  locked: boolean;
  /** The repository or another worktree lies inside the path. */
  containsOther: boolean;
}

async function canonical(path: string): Promise<string> {
  return canonicalWorktreePath(path);
}

export async function listWorktrees(repo: string): Promise<{ path: string; locked: boolean }[]> {
  return listRepoWorktrees(repo);
}

/** Classify `path` against the worktrees of `repo` (see `WorktreeState`). */
export async function worktreeState(repo: string, path: string): Promise<WorktreeInfo> {
  const target = await canonical(path);
  let registered = false;
  let locked = false;
  let containsOther = false;
  const listed = await listWorktrees(repo).catch(() => [] as { path: string; locked: boolean }[]);
  for (const wt of listed) {
    const other = await canonical(wt.path);
    if (other === target) {
      registered = true;
      locked = wt.locked;
    } else if (isInside(target, other)) {
      containsOther = true;
    }
  }
  if (isInside(target, await canonical(repo))) containsOther = true;

  const info = { registered, locked, containsOther };
  const stat = await lstat(path).catch(() => undefined);
  if (!stat) return { state: "missing", ...info };
  if (stat.isSymbolicLink() || !stat.isDirectory()) return { state: "orphan", ...info };
  const dotGit = await lstat(resolve(path, ".git")).catch(() => undefined);
  if (!dotGit) return { state: "orphan", ...info };
  return { state: dotGit.isFile() && registered ? "registered" : "foreign", ...info };
}

/** Whether a registered worktree has uncommitted changes (ignored files don't count). */
async function isDirty(path: string): Promise<boolean> {
  const status = await git(path, ["status", "--porcelain"]);
  return status.stdout.toString("utf8").trim() !== "";
}

/**
 * Decide whether `workspace.remove` may delete the path, before anything is touched (terminals
 * and processes in it are stopped only after this passes). Refuses (`not_a_worktree`) anything
 * that isn't a linked worktree of the repository, unless it is an orphan inside CodeDen's
 * worktree folder, and anything containing the repository or another worktree. Unless forced,
 * keeps a locked worktree (`worktree_locked`) or one with uncommitted changes
 * (`worktree_dirty`); ignored files (build output, `node_modules`) don't count.
 */
export async function assertRemovable(
  cmd: RunnerCommandOf<"workspace.remove">,
  home: string,
): Promise<WorktreeInfo> {
  const path = resolve(cmd.path);
  const info = await worktreeState(cmd.repoPath, path);
  const leftAlone = (why: string) =>
    new CommandError("not_a_worktree", `${path} ${why}, so it was left alone`);
  if (info.state === "missing") return info;
  if (info.containsOther) throw leftAlone("contains the repository or another worktree");
  if (info.state === "foreign") throw leftAlone("is not a worktree of this repository");
  if (info.state === "orphan" && !isManagedWorktreePath(home, path)) {
    throw leftAlone("is no longer a git worktree and is outside AgentFlow's worktree folder");
  }
  if (info.state !== "registered" || cmd.force) return info;
  if (info.locked) {
    throw new CommandError(
      "worktree_locked",
      `${path} is locked; unlock it or remove it with force`,
    );
  }
  if (await isDirty(path)) {
    throw new CommandError(
      "worktree_dirty",
      `${path} has uncommitted changes; commit them or remove it with force`,
    );
  }
  return info;
}

export interface PruneWorktreesOptions {
  home?: string;
  targetPath?: string;
  force?: boolean;
  log?: (message: string) => void;
  runPrune?: (repo: string) => Promise<unknown>;
  listWorktrees?: (repo: string) => Promise<{ path: string; locked: boolean }[]>;
  skipLock?: boolean;
}

/** Drop git's records of worktrees whose folders are gone. */
export async function pruneWorktrees(
  repo: string,
  opts: PruneWorktreesOptions = {},
): Promise<boolean> {
  const runPrune =
    opts.runPrune ??
    (opts.targetPath
      ? (dir: string) =>
          pruneSingleWorktreeMetadata(dir, opts.targetPath as string, {
            force: opts.force,
            log: opts.log,
          })
      : async (dir: string) => {
          opts.log?.(`worktree prune skipped for ${dir}: no targetPath specified`);
          return undefined;
        });
  const readWorktrees = opts.listWorktrees ?? listWorktrees;
  const execute = () =>
    opts.skipLock ? runPrune(repo) : withCommonDirLock(repo, "worktree", () => runPrune(repo));
  const genBefore = opts.home
    ? pendingPruneGeneration(opts.home, repo, opts.targetPath)
    : undefined;
  try {
    await execute();
  } catch (error) {
    opts.log?.(
      `worktree prune deferred for ${repo}: ${error instanceof Error ? error.message : String(error)}`,
    );
    if (opts.home) {
      await recordPendingPrune(opts.home, repo, opts.targetPath, opts.log).catch((recordErr) => {
        opts.log?.(
          `worktree prune record failed for ${repo}: ${recordErr instanceof Error ? recordErr.message : String(recordErr)}`,
        );
      });
    }
    return false;
  }
  if (opts.targetPath) {
    const target = await canonical(opts.targetPath);
    let remaining = false;
    try {
      for (const wt of await readWorktrees(repo)) {
        if ((await canonical(wt.path)) === target) {
          remaining = true;
          break;
        }
      }
    } catch (error) {
      remaining = true;
      opts.log?.(
        `worktree list check failed for ${repo}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
    if (remaining) {
      if (opts.home) {
        await recordPendingPrune(opts.home, repo, opts.targetPath, opts.log).catch((recordErr) => {
          opts.log?.(
            `worktree prune record failed for ${repo}: ${recordErr instanceof Error ? recordErr.message : String(recordErr)}`,
          );
        });
      }
      return false;
    }
  }
  if (opts.home) {
    await clearPendingPrune(opts.home, repo, genBefore, opts.targetPath, opts.log).catch(
      (clearErr) => {
        opts.log?.(
          `worktree prune clear failed for ${repo}: ${clearErr instanceof Error ? clearErr.message : String(clearErr)}`,
        );
      },
    );
  }
  return true;
}

/**
 * `workspace.remove`: delete a session worktree and git's record of it. Idempotent: a missing
 * path, or a half-deleted orphan inside `<home>/wt`, ends removed too. The folder goes to the
 * trash or is deleted in place, never through a link (`discardFolder`), then
 * `git worktree prune` drops the record. The branch stays unless `deleteBranch` names it.
 */
export async function removeWorkspace(
  cmd: RunnerCommandOf<"workspace.remove">,
  home: string,
  log?: (message: string) => void,
): Promise<RunnerCommandResult<"workspace.remove">> {
  const path = resolve(cmd.path);
  const info = await assertRemovable(cmd, home);
  const registered = info.state === "registered";
  const wasDetached = registered && (await currentBranch(path)) === null;
  const discardedChanges = registered && cmd.force === true && (await isDirty(path));
  try {
    if (registered && info.locked) {
      await git(cmd.repoPath, ["worktree", "unlock", path]).catch(() => undefined);
    }
    if (info.state !== "missing") await discardFolder(home, path, log);
  } finally {
    // Also after a failure: if an in-place delete got past `.git`, the record is stale and the
    // leftover folder is an orphan the next attempt deletes.
    await pruneWorktrees(cmd.repoPath, { home, targetPath: path, force: cmd.force, log });
    await retryPendingPrunes(home, { log, skip: [cmd.repoPath] }).catch((retryErr) => {
      log?.(
        `worktree pending prune retry failed: ${retryErr instanceof Error ? retryErr.message : String(retryErr)}`,
      );
    });
  }
  if (cmd.deleteBranch && !wasDetached) {
    await git(cmd.repoPath, ["branch", "-D", cmd.deleteBranch]).catch(() => undefined);
  }
  return { removed: true, ...(discardedChanges ? { discardedChanges } : {}) };
}
