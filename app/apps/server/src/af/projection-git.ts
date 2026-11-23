import type { DatabaseSync } from "node:sqlite";
import { GitHubRepo } from "@codeden/contracts";
import { z } from "zod";
import { GITHUB_DISPLAY_PREFIX } from "./projection-sqlite";
import type { ProjectionProjectRecord } from "./projection-types";

const PROJECT_GIT_RETRY_MS = 60_000;

const ProjectGitCache = z.object({
  path: z.string(),
  github: GitHubRepo.nullable(),
  defaultBranch: z.string().nullable().optional(),
  retryAfter: z.number().nullable(),
});

export interface PendingProjectGitEntry {
  path: string;
  github?: GitHubRepo | null;
  defaultBranch?: string | null;
  retryAfter: number;
}

function isProjectGitFresh(cache: z.infer<typeof ProjectGitCache> | undefined): boolean {
  return (
    cache?.defaultBranch !== undefined &&
    (cache.retryAfter === null || Date.now() < cache.retryAfter)
  );
}

export function rememberProjectGitInDb(
  client: DatabaseSync,
  pendingMap: Map<string, PendingProjectGitEntry>,
  project: ProjectionProjectRecord,
  canonical: string,
  display:
    | { github?: GitHubRepo | null; defaultBranch?: string | null; retry: boolean }
    | undefined,
): void {
  const retryAfter = Date.now() + PROJECT_GIT_RETRY_MS;
  if (display?.github === undefined || display.defaultBranch === undefined) {
    const current = client
      .prepare("SELECT path FROM projects WHERE id = ? AND path = ?")
      .get(project.id, project.path);
    if (current) {
      const previous = pendingMap.get(project.id);
      const pending = previous?.path === canonical ? previous : undefined;
      pendingMap.set(project.id, {
        path: canonical,
        github: display?.github === undefined ? pending?.github : display.github,
        defaultBranch:
          display?.defaultBranch === undefined ? pending?.defaultBranch : display.defaultBranch,
        retryAfter,
      });
    }
    return;
  }
  const saved = client
    .prepare(
      `INSERT INTO meta (k, v) SELECT ?, ? FROM projects WHERE id = ? AND path = ?
       ON CONFLICT(k) DO UPDATE SET v = excluded.v`,
    )
    .run(
      `${GITHUB_DISPLAY_PREFIX}${project.id}`,
      JSON.stringify({
        path: canonical,
        github: display.github,
        defaultBranch: display.defaultBranch,
        retryAfter: display.retry ? retryAfter : null,
      }),
      project.id,
      project.path,
    );
  if (saved.changes) pendingMap.delete(project.id);
}

export function readProjectGitFromRaw(
  raw: string | null,
  path: string,
): z.infer<typeof ProjectGitCache> | undefined {
  if (!raw) return undefined;
  try {
    const saved = ProjectGitCache.safeParse(JSON.parse(raw));
    return saved.success && saved.data.path === path ? saved.data : undefined;
  } catch {
    return undefined;
  }
}

export function resolveProjectGitState(
  cached: z.infer<typeof ProjectGitCache> | undefined,
  pending: PendingProjectGitEntry | undefined,
  path: string,
) {
  const defaultBranch =
    cached?.defaultBranch === undefined ? cached?.github?.defaultBranch : cached.defaultBranch;
  if (defaultBranch !== undefined) {
    return { github: cached?.github, defaultBranch, ready: isProjectGitFresh(cached) };
  }
  return pending?.path === path
    ? { github: pending.github, defaultBranch: pending.defaultBranch, ready: false }
    : undefined;
}

export function projectGitNeedsRefresh(
  cached: z.infer<typeof ProjectGitCache> | undefined,
  pending: PendingProjectGitEntry | undefined,
  path: string,
): boolean {
  if (pending?.path === path) return Date.now() >= pending.retryAfter;
  return !isProjectGitFresh(cached);
}
