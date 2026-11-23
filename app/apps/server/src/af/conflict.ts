import { existsSync } from "node:fs";
import type { Exec } from "../services/exec";
import { isValidWorktreePath, type ProjectionDb, type ProjectionRunRecord } from "./projection-db";

export interface AfWorktreeOverlap {
  readonly project: string;
  readonly runA: string;
  readonly runB: string;
  readonly keyA: string;
  readonly keyB: string;
  readonly titleA: string | null;
  readonly titleB: string | null;
  readonly files: readonly string[];
}

export interface AfConflictTrackerDeps {
  readonly db: ProjectionDb;
  readonly exec: Exec;
  readonly intervalMs?: number;
  readonly onUpdated?: () => void;
  readonly log?: (message: string) => void;
}

const LIVE_CONFLICT_STATES = new Set(["WORKING", "IDLE", "PAUSED", "NEEDS_YOU"]);

function withNoAutoMaintenanceEnv(env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const rawCount = Number.parseInt(env.GIT_CONFIG_COUNT ?? "", 10);
  const count = Number.isInteger(rawCount) && rawCount > 0 ? rawCount : 0;
  const hasEntry = (key: string, value: string): boolean => {
    for (let i = count - 1; i >= 0; i -= 1) {
      if (env[`GIT_CONFIG_KEY_${i}`]?.toLowerCase() === key) {
        return env[`GIT_CONFIG_VALUE_${i}`] === value;
      }
    }
    return false;
  };
  const additions: Array<[string, string]> = [];
  if (!hasEntry("maintenance.auto", "false")) additions.push(["maintenance.auto", "false"]);
  if (!hasEntry("gc.auto", "0")) additions.push(["gc.auto", "0"]);
  if (additions.length === 0) return env;
  const next: NodeJS.ProcessEnv = { ...env };
  let idx = count;
  for (const [key, value] of additions) {
    next[`GIT_CONFIG_KEY_${idx}`] = key;
    next[`GIT_CONFIG_VALUE_${idx}`] = value;
    idx += 1;
  }
  next.GIT_CONFIG_COUNT = String(idx);
  return next;
}

function isSafeGitRef(value: string): boolean {
  return (
    value.length > 0 &&
    !value.startsWith("-") &&
    !value.includes("..") &&
    !/[\s\0\p{Cc}]/u.test(value)
  );
}

function resolveRunBase(
  run: ProjectionRunRecord,
  projectPath: string,
  db: ProjectionDb,
): string | null {
  let candidate: string | undefined;
  if (typeof run.row.base === "string" && run.row.base.length > 0) {
    candidate = run.row.base;
  } else if (typeof run.row.base_branch === "string" && run.row.base_branch.length > 0) {
    candidate = run.row.base_branch;
  } else {
    candidate = db.getProjectGit(run.project, projectPath)?.defaultBranch ?? "main";
  }
  return isSafeGitRef(candidate) ? candidate : null;
}

function parseChangedFiles(stdout: string): string[] {
  const unique = new Set<string>();
  for (const line of stdout.split("\n")) {
    const trimmed = line.trim();
    if (trimmed.length > 0) unique.add(trimmed);
  }
  return [...unique].sort((a, b) => a.localeCompare(b));
}

function intersectFiles(a: readonly string[], b: readonly string[]): string[] {
  const bSet = new Set(b);
  return a.filter((path) => bSet.has(path));
}

export class AfConflictTracker {
  private readonly shutdown = new AbortController();
  private overlaps: AfWorktreeOverlap[] = [];
  private inFlight: Promise<AfWorktreeOverlap[]> | undefined;
  private rerunPending = false;
  private timer: ReturnType<typeof setInterval> | undefined;

  constructor(private readonly deps: AfConflictTrackerDeps) {}

  start(intervalMs = this.deps.intervalMs ?? 15_000): void {
    if (this.timer || this.shutdown.signal.aborted) return;
    this.timer = setInterval(() => {
      void this.refresh();
    }, intervalMs);
    this.timer.unref?.();
    void this.refresh();
  }

  async stop(): Promise<void> {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }
    this.shutdown.abort();
    await this.inFlight?.catch(() => undefined);
  }

  getOverlaps(projectId?: string): readonly AfWorktreeOverlap[] {
    if (!this.deps.db.isInitialized()) return [];
    const liveKeysByRun = new Map<string, string>();
    for (const run of this.deps.db.dumpSnapshot().runs) {
      if (LIVE_CONFLICT_STATES.has(run.card_state)) {
        liveKeysByRun.set(`${run.project}:${run.run}`, run.card_state);
      }
    }
    return this.overlaps.filter((overlap) => {
      if (projectId && overlap.project !== projectId) return false;
      return (
        liveKeysByRun.has(`${overlap.project}:${overlap.runA}`) &&
        liveKeysByRun.has(`${overlap.project}:${overlap.runB}`)
      );
    });
  }

  async refresh(): Promise<AfWorktreeOverlap[]> {
    if (this.shutdown.signal.aborted) return this.overlaps;
    if (this.inFlight) {
      this.rerunPending = true;
      return this.inFlight;
    }
    this.inFlight = this.runLoop().finally(() => {
      this.inFlight = undefined;
    });
    return this.inFlight;
  }

  private async runLoop(): Promise<AfWorktreeOverlap[]> {
    do {
      this.rerunPending = false;
      const next = await this.compute();
      if (this.shutdown.signal.aborted) break;
      const changed = JSON.stringify(next) !== JSON.stringify(this.overlaps);
      this.overlaps = next;
      if (changed) this.deps.onUpdated?.();
    } while (this.rerunPending && !this.shutdown.signal.aborted);
    return this.overlaps;
  }

  private async compute(): Promise<AfWorktreeOverlap[]> {
    if (!this.deps.db.isInitialized() || this.shutdown.signal.aborted) {
      return [];
    }
    const dump = this.deps.db.dumpSnapshot();
    const projectById = new Map(dump.projects.map((p) => [p.id, p]));
    const cardsByRun = new Map(
      dump.cards.filter((c) => c.run !== null).map((c) => [`${c.project}:${c.run}`, c]),
    );
    const liveByProject = new Map<string, ProjectionRunRecord[]>();

    for (const run of dump.runs) {
      if (!LIVE_CONFLICT_STATES.has(run.card_state)) continue;
      const wt = run.row.worktree;
      if (!isValidWorktreePath(wt) || !existsSync(wt)) continue;
      const list = liveByProject.get(run.project) ?? [];
      list.push(run);
      liveByProject.set(run.project, list);
    }

    const result: AfWorktreeOverlap[] = [];
    for (const [projectId, projectRuns] of liveByProject) {
      if (projectRuns.length < 2 || this.shutdown.signal.aborted) continue;
      const project = projectById.get(projectId);
      if (!project) continue;
      const sortedRuns = [...projectRuns].sort((a, b) => a.run.localeCompare(b.run));
      const changedByRun = new Map<string, string[]>();

      for (const run of sortedRuns) {
        if (this.shutdown.signal.aborted) break;
        const worktree = run.row.worktree;
        if (!isValidWorktreePath(worktree)) continue;
        const base = resolveRunBase(run, project.path, this.deps.db);
        if (!base) continue;
        try {
          const gitRes = await this.deps.exec(
            "git",
            ["diff", "--no-ext-diff", "--no-textconv", "--name-only", `${base}..HEAD`, "--"],
            {
              cwd: worktree,
              env: withNoAutoMaintenanceEnv(process.env),
              timeoutMs: 10_000,
              signal: this.shutdown.signal,
            },
          );
          if (gitRes.code === 0) {
            const files = parseChangedFiles(gitRes.stdout);
            if (files.length > 0) changedByRun.set(run.run, files);
          }
        } catch (error) {
          this.deps.log?.(
            `conflict tracker: git diff failed for ${run.run}: ${error instanceof Error ? error.message : String(error)}`,
          );
        }
      }

      for (let i = 0; i < sortedRuns.length; i += 1) {
        const a = sortedRuns[i];
        const filesA = a ? changedByRun.get(a.run) : undefined;
        if (!a || !filesA) continue;
        for (let j = i + 1; j < sortedRuns.length; j += 1) {
          const b = sortedRuns[j];
          const filesB = b ? changedByRun.get(b.run) : undefined;
          if (!b || !filesB) continue;
          const overlapFiles = intersectFiles(filesA, filesB);
          if (overlapFiles.length === 0) continue;
          const cardA = cardsByRun.get(`${projectId}:${a.run}`);
          const cardB = cardsByRun.get(`${projectId}:${b.run}`);
          result.push({
            project: projectId,
            runA: a.run,
            runB: b.run,
            keyA: cardA?.key ?? a.origin ?? `run:${a.run}`,
            keyB: cardB?.key ?? b.origin ?? `run:${b.run}`,
            titleA: cardA?.title ?? null,
            titleB: cardB?.title ?? null,
            files: overlapFiles,
          });
        }
      }
    }

    return result;
  }
}
