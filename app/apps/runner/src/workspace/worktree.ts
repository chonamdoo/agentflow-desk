import { createHash } from "node:crypto";
import { existsSync, readdirSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import type { RunnerCommandOf, RunnerCommandResult, RunnerEvent } from "@codeden/contracts";
import { CommandError } from "../errors";
import { restoreFiles, topLevel } from "../git/checkpoints";
import { git, gitOk, gitText, isWorkTree } from "../git/exec";
import { currentBranch, defaultBranch } from "../git/ops";
import type { ProcessSupervisor } from "../process/supervisor";
import { endProcessesInside } from "../process/worktree-processes";
import { insideAgentFlow } from "../util/af-paths";
import { prepareClone } from "./clone";
import { PROJECT_CONFIG_PATH, readProjectConfig } from "./project-config";
import { pruneWorktrees, removeWorkspace, worktreeState } from "./removal";
import { withCommonDirLock } from "./repo-lock";
import { runSetup, type SetupStep } from "./setup";
import { discardFolder, isManagedWorktreePath } from "./trash";

export interface WorkspaceContext {
  home: string;
  supervisor: ProcessSupervisor;
  emit: (event: RunnerEvent) => void;
  isAfSession?: (sessionId: string) => boolean;
  isAfWorktree?: (worktreePath: string) => boolean;
}

/** Short, path-safe form of a session id (worktree directory and default branch name). */
export function sessionShort(sessionId: string): string {
  const cleaned = sessionId.toLowerCase().replace(/[^a-z0-9]/g, "");
  if (cleaned.length >= 4) return cleaned.slice(0, 8);
  return createHash("sha256").update(sessionId).digest("hex").slice(0, 8);
}

/** Project slug from a repo path when the server didn't send one. */
export function slugFromPath(repoPath: string): string {
  const slug = basename(resolve(repoPath))
    .toLowerCase()
    .replace(/[^a-z0-9-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
  return slug || "project";
}

/** The project folder of a strategy that needs one (the schema requires it for all but `clone`). */
function repoPathOf(cmd: RunnerCommandOf<"workspace.prepare">): string {
  if (!cmd.repoPath) throw new CommandError("bad_request", "repoPath is required");
  return cmd.repoPath;
}

function branchExists(cwd: string, branch: string): Promise<boolean> {
  return gitOk(cwd, ["show-ref", "--verify", "--quiet", `refs/heads/${branch}`]);
}

async function uniqueBranch(cwd: string, wanted: string): Promise<string> {
  if (!(await branchExists(cwd, wanted))) return wanted;
  for (let i = 2; i < 100; i++) {
    const candidate = `${wanted}-${i}`;
    if (!(await branchExists(cwd, candidate))) return candidate;
  }
  throw new CommandError("branch_exists", `No free branch name for ${wanted}`);
}

/**
 * The ref a new worktree branches from: `cmd.baseRef`, else the repository's default branch.
 * After a successful `fetch`, a local branch with nothing of its own is swapped for its freshly
 * fetched `origin/` copy (see `freshestBase`). A failed fetch (offline) keeps the local ref.
 */
async function resolveBase(
  repo: string,
  cmd: RunnerCommandOf<"workspace.prepare">,
): Promise<string> {
  let fetched = false;
  const hasOrigin = await gitOk(repo, ["config", "--get", "remote.origin.url"]);
  if (cmd.fetch && hasOrigin) {
    fetched = await git(repo, ["fetch", "--prune", "origin"], {
      timeoutMs: 120_000,
      sessionId: cmd.sessionId,
    }).then(
      () => true,
      () => false,
    );
  }
  const base = cmd.baseRef ?? (await defaultBranch(repo)) ?? "HEAD";
  return fetched ? freshestBase(repo, base) : base;
}

/**
 * `origin/<base>` when the local branch `<base>` is behind it or equal (an ancestor), or
 * missing; otherwise `base`. A local branch that is ahead or has diverged is kept: its own
 * commits are the user's. Refs that aren't plain branch names (`origin/x`, a commit, `HEAD`)
 * are returned as they are.
 */
export async function freshestBase(repo: string, base: string): Promise<string> {
  if (base === "HEAD" || base.startsWith("origin/")) return base;
  const remote = `refs/remotes/origin/${base}`;
  if (!(await gitOk(repo, ["rev-parse", "--verify", "--quiet", remote]))) return base;
  if (!(await branchExists(repo, base))) return `origin/${base}`;
  const behind = await gitOk(repo, ["merge-base", "--is-ancestor", `refs/heads/${base}`, remote]);
  return behind ? `origin/${base}` : base;
}

function isEmptyDir(path: string): boolean {
  try {
    return readdirSync(path).length === 0;
  } catch {
    return false;
  }
}

/**
 * Make `path` ready for `git worktree add`: reuse a worktree of this repository, delete the
 * orphan folder an interrupted removal left inside `<home>/wt` (stopping processes in it
 * first), and drop git's stale record of it. Returns the worktree to reuse, if any.
 */
async function clearTarget(
  repo: string,
  path: string,
  ctx: WorkspaceContext,
  skipPruneLock = false,
): Promise<{ cwd: string; branch: string | null; created: boolean } | null> {
  const info = await worktreeState(repo, path);
  if (info.state === "registered") {
    return { cwd: path, branch: await currentBranch(path), created: false };
  }
  if (info.state === "orphan" && isManagedWorktreePath(ctx.home, path) && !info.containsOther) {
    await ctx.supervisor.killUnder(path);
    await endProcessesInside(path, { home: ctx.home, removing: true });
    await discardFolder(ctx.home, path);
  } else if (info.state !== "missing" && !isEmptyDir(path)) {
    throw new CommandError("path_exists", `${path} exists and is not a worktree`);
  }
  if (info.registered) {
    await pruneWorktrees(repo, { home: ctx.home, targetPath: path, skipLock: skipPruneLock });
  }
  return null;
}

const DETACHED_SHA_INPUT_RE = /^[0-9a-fA-F]{7,64}$/;
const RESOLVED_COMMIT_SHA_RE = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/;
const MISSING_REMOTE_COMMIT_RE =
  /couldn't find remote ref|not our ref|no such ref|want [0-9a-f]{40,64} not valid|unadvertised object/i;

async function headCommitSha(cwd: string): Promise<string | null> {
  const sha = await gitText(cwd, ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).catch(
    () => "",
  );
  const lower = sha.trim().toLowerCase();
  return RESOLVED_COMMIT_SHA_RE.test(lower) ? lower : null;
}

async function isWorktreeDirty(cwd: string): Promise<boolean> {
  const status = await git(cwd, ["status", "--porcelain"]);
  return status.stdout.toString("utf8").trim() !== "";
}

async function resolveLocalCommitOid(repo: string, requestedLower: string): Promise<string | null> {
  if (RESOLVED_COMMIT_SHA_RE.test(requestedLower)) {
    const out = await gitText(repo, [
      "rev-parse",
      "--verify",
      "--quiet",
      `${requestedLower}^{commit}`,
    ]).catch(() => "");
    const lower = out.trim().toLowerCase();
    return lower === requestedLower ? lower : null;
  }
  const raw = await gitText(repo, ["rev-parse", `--disambiguate=${requestedLower}`]).catch(
    () => "",
  );
  if (!raw) return null;
  const candidates = new Set<string>();
  for (const line of raw.split(/\r?\n/)) {
    const candidate = line.trim().toLowerCase();
    if (RESOLVED_COMMIT_SHA_RE.test(candidate) && candidate.startsWith(requestedLower)) {
      candidates.add(candidate);
    }
  }
  const commits: string[] = [];
  for (const candidate of candidates) {
    const kind = await gitText(repo, ["cat-file", "-t", candidate]).catch(() => "");
    if (kind.trim() === "commit") commits.push(candidate);
    if (commits.length > 1) return null;
  }
  return commits.length === 1 ? (commits[0] ?? null) : null;
}

async function resolveCommitSha(
  repo: string,
  requestedSha: string,
  cmd: RunnerCommandOf<"workspace.prepare">,
): Promise<string> {
  if (!DETACHED_SHA_INPUT_RE.test(requestedSha)) {
    throw new CommandError("bad_request", "detachedSha must be a 7-64 character hex commit SHA");
  }
  const requestedLower = requestedSha.toLowerCase();
  const immediate = await resolveLocalCommitOid(repo, requestedLower);
  if (immediate) return immediate;
  const hasOrigin = await gitOk(repo, ["config", "--get", "remote.origin.url"]);
  if (cmd.fetch && hasOrigin) {
    const fetched = await withCommonDirLock(repo, "fetch", async () => {
      const rechecked = await resolveLocalCommitOid(repo, requestedLower);
      if (rechecked) return rechecked;
      let fetchFailure: CommandError | undefined;
      try {
        await git(repo, ["fetch", "--prune", "origin"], {
          timeoutMs: 120_000,
          credential: cmd.credential,
          sessionId: cmd.sessionId,
        });
      } catch (error) {
        if (error instanceof CommandError && error.code === "git_timeout") throw error;
        if (error instanceof CommandError) fetchFailure = error;
        else throw error;
      }
      const afterOriginFetch = await resolveLocalCommitOid(repo, requestedLower);
      if (afterOriginFetch) return afterOriginFetch;
      if (RESOLVED_COMMIT_SHA_RE.test(requestedLower)) {
        try {
          await git(repo, ["fetch", "--no-tags", "origin", requestedLower], {
            timeoutMs: 120_000,
            credential: cmd.credential,
            sessionId: cmd.sessionId,
          });
        } catch (error) {
          if (error instanceof CommandError && error.code === "git_timeout") throw error;
          if (error instanceof CommandError) {
            if (!MISSING_REMOTE_COMMIT_RE.test(error.message)) {
              fetchFailure ??= error;
            }
          } else {
            throw error;
          }
        }
        const afterShaFetch = await resolveLocalCommitOid(repo, requestedLower);
        if (afterShaFetch) return afterShaFetch;
      }
      if (fetchFailure) throw fetchFailure;
      return null;
    });
    if (fetched) return fetched;
  }
  throw new CommandError("invalid_commit", `Commit ${requestedSha} not found in repository`);
}

function detachedDirSegment(sessionId: string): string {
  const short = sessionShort(sessionId);
  const hash = createHash("sha256").update(sessionId).digest("hex").slice(0, 8);
  return `${short}-${hash}`;
}

async function createWorktree(
  cmd: RunnerCommandOf<"workspace.prepare">,
  ctx: WorkspaceContext,
): Promise<{
  cwd: string;
  branch: string | null;
  created: boolean;
  newBranch?: boolean;
  detachedSha?: string;
}> {
  const repoPath = repoPathOf(cmd);
  const repo = await topLevel(repoPath).catch(() => {
    throw new CommandError("not_a_repo", `${repoPath} is not a git repository`);
  });
  const short = sessionShort(cmd.sessionId);
  const slug = cmd.projectSlug ?? slugFromPath(repo);
  const defaultSegment = cmd.detachedSha !== undefined ? detachedDirSegment(cmd.sessionId) : short;
  const path = resolve(cmd.path ?? join(ctx.home, "wt", slug, defaultSegment));
  if (cmd.detachedSha !== undefined) {
    if (cmd.branch !== undefined) {
      throw new CommandError("bad_request", "detachedSha cannot be combined with branch");
    }
    if (cmd.restoreCheckpoint !== undefined) {
      throw new CommandError(
        "bad_request",
        "detachedSha cannot be combined with restoreCheckpoint",
      );
    }
    const resolvedSha = await resolveCommitSha(repo, cmd.detachedSha, cmd);
    return withCommonDirLock(repo, "worktree", async () => {
      const reuse = await clearTarget(repo, path, ctx, true);
      if (reuse) {
        const currentHead = await headCommitSha(reuse.cwd);
        if (reuse.branch !== null || currentHead !== resolvedSha) {
          throw new CommandError(
            "worktree_mismatch",
            `${path} is not detached at commit ${resolvedSha}`,
          );
        }
        if (await isWorktreeDirty(reuse.cwd)) {
          throw new CommandError(
            "worktree_dirty",
            `${path} has uncommitted changes and cannot be reused as a clean detached worktree`,
          );
        }
        return { cwd: reuse.cwd, branch: null, created: false, detachedSha: resolvedSha };
      }
      await mkdir(dirname(path), { recursive: true });
      await git(repo, ["worktree", "add", "--detach", path, resolvedSha], {
        timeoutMs: 10 * 60_000,
        sessionId: cmd.sessionId,
      });
      return { cwd: path, branch: null, created: true, detachedSha: resolvedSha };
    });
  }
  const reuse = await clearTarget(repo, path, ctx);
  if (reuse) return reuse;
  await mkdir(dirname(path), { recursive: true });
  const base = await resolveBase(repo, cmd);
  if (cmd.branch && (await branchExists(repo, cmd.branch))) {
    await git(repo, ["worktree", "add", path, cmd.branch], {
      timeoutMs: 10 * 60_000,
      sessionId: cmd.sessionId,
    });
    return { cwd: path, branch: cmd.branch, created: true };
  }
  const branch = cmd.branch ?? (await uniqueBranch(repo, `codeden/${short}`));
  await git(repo, ["worktree", "add", "--no-track", "-b", branch, path, base], {
    timeoutMs: 10 * 60_000,
    sessionId: cmd.sessionId,
  });
  return { cwd: path, branch, created: true, newBranch: true };
}

/**
 * Give a new fork worktree its source's checkpoint (§9). If that fails, the worktree (and the
 * branch, when it was just made) is removed again, so a later attempt starts clean and
 * restores instead of reusing a worktree that never got the source's files.
 */
async function restoreForkStart(
  cmd: RunnerCommandOf<"workspace.prepare">,
  target: { cwd: string; branch: string | null; newBranch?: boolean },
  ctx: WorkspaceContext,
): Promise<void> {
  const from = cmd.restoreCheckpoint;
  if (!from) return;
  try {
    await restoreFiles(target.cwd, from.sessionId, from.index);
  } catch (error) {
    const undo = {
      name: "workspace.remove" as const,
      repoPath: repoPathOf(cmd),
      path: target.cwd,
      force: true,
      ...(target.newBranch && target.branch ? { deleteBranch: target.branch } : {}),
    };
    await removeWorkspace(undo, ctx.home).catch(() => undefined);
    throw error;
  }
}

/**
 * `workspace.prepare` (§9): resolve the session's working directory (repo root, an existing
 * worktree, a new worktree under `<home>/wt/<slug>/<short>` on a new branch, or a clone under
 * `<home>/ws/<short>` for a runner that doesn't share the server's disk), restore a
 * forked session's starting checkpoint into a new one, then run `.codeden/project.json` setup
 * (new worktrees and clones only) and the explicit setup commands. Project setup that matches
 * none of `seenSetups` is held instead (`heldSetup`): it came from a change no person has seen.
 */
export async function prepareWorkspace(
  cmd: RunnerCommandOf<"workspace.prepare">,
  ctx: WorkspaceContext,
): Promise<RunnerCommandResult<"workspace.prepare">> {
  if (cmd.detachedSha !== undefined && cmd.strategy !== "worktree") {
    throw new CommandError("bad_request", "detachedSha is only supported with worktree strategy");
  }
  let target: { cwd: string; branch: string | null; created: boolean; detachedSha?: string };
  switch (cmd.strategy) {
    case "repo_root": {
      const repoPath = repoPathOf(cmd);
      if (!existsSync(repoPath)) throw new CommandError("not_found", `${repoPath} not found`);
      const isRepo = await isWorkTree(repoPath);
      const cwd = isRepo ? await topLevel(repoPath) : resolve(repoPath);
      target = { cwd, branch: isRepo ? await currentBranch(cwd) : null, created: false };
      break;
    }
    case "existing": {
      if (!cmd.path || !existsSync(cmd.path)) {
        throw new CommandError("not_found", `Existing worktree ${cmd.path ?? "(none)"} not found`);
      }
      if (!(await isWorkTree(cmd.path))) {
        throw new CommandError("not_a_repo", `${cmd.path} is not a git worktree`);
      }
      target = { cwd: resolve(cmd.path), branch: await currentBranch(cmd.path), created: false };
      break;
    }
    case "worktree": {
      const { newBranch, ...made } = await createWorktree(cmd, ctx);
      // A fork starts where its source left off: that checkpoint's files, uncommitted, on top
      // of the branch. Only on creation, so a retried start never overwrites the fork's work.
      if (made.created) await restoreForkStart(cmd, { ...made, newBranch }, ctx);
      target = made;
      break;
    }
    case "clone":
      target = await prepareClone(cmd, ctx.home, sessionShort(cmd.sessionId));
      break;
  }

  const { config, error } = await readProjectConfig(target.cwd);
  if (error) {
    ctx.emit({
      kind: "workspace.setup",
      sessionId: cmd.sessionId,
      status: "failed",
      command: ".codeden/project.json",
      output: error,
    });
  }
  const isAf =
    (ctx.isAfSession?.(cmd.sessionId) ?? false) ||
    (ctx.isAfWorktree?.(target.cwd) ?? false) ||
    insideAgentFlow(target.cwd);
  const isDetached = cmd.detachedSha !== undefined;
  const allowProjectSetup = isDetached
    ? cmd.runProjectSetup === true
    : cmd.runProjectSetup !== false;
  const project = !isAf && target.created && allowProjectSetup ? (config?.setup ?? []) : [];
  const approvedProjectSetup = isDetached
    ? cmd.seenSetups !== undefined && seen(project, cmd.seenSetups)
    : seen(project, cmd.seenSetups);
  const held = project.length > 0 && !approvedProjectSetup;
  const commands = isAf ? [] : [...(held ? [] : project), ...cmd.setupCommands];
  let setup: SetupStep[] = [];
  if (commands.length > 0) {
    setup = await runSetup({
      sessionId: cmd.sessionId,
      cwd: target.cwd,
      commands,
      supervisor: ctx.supervisor,
      emit: ctx.emit,
    });
  }
  if (!held) return { ...target, config, setup };
  return {
    ...target,
    config,
    setup,
    heldSetup: { commands: project, ...(await lastChange(target.cwd)) },
  };
}

/** Whether a person has seen this setup (`seenSetups`; none given: no gate). */
function seen(commands: readonly string[], seenSetups: readonly string[][] | undefined): boolean {
  if (!seenSetups) return true;
  return seenSetups.some(
    (list) => list.length === commands.length && list.every((c, i) => c === commands[i]),
  );
}

/** The last commit that changed `.codeden/project.json` here (for "changed in #N"). */
async function lastChange(cwd: string): Promise<{ commit: string | null; subject: string | null }> {
  const out = await git(cwd, ["log", "-1", "--format=%h%x00%s", "--", PROJECT_CONFIG_PATH]).then(
    (r) => r.stdout.toString("utf8").trim(),
    () => "",
  );
  const [commit, subject] = out.split("\0");
  return { commit: commit || null, subject: subject || null };
}
