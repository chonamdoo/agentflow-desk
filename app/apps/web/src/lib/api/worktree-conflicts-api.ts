import { z } from "zod";
import { ApiRequestError, type Fetcher } from "./http";

const ConflictSessionSchema = z.object({
  id: z.string(),
  title: z.string(),
});

const WorktreeConflictsSchema = z.object({
  conflicts: z.array(
    z.object({
      sessionA: ConflictSessionSchema,
      sessionB: ConflictSessionSchema,
      sameWorktree: z.boolean(),
      overlappingPaths: z.array(z.string()),
      overlappingCount: z.number().int().nonnegative(),
    }),
  ),
  truncated: z.boolean(),
});

export type WorktreeConflicts = z.infer<typeof WorktreeConflictsSchema>;

export interface WorktreeConflictsApi {
  list(projectId: string, signal?: AbortSignal): Promise<WorktreeConflicts | null>;
}

export function httpWorktreeConflictsApi(http: Fetcher): WorktreeConflictsApi {
  return {
    list: (projectId, signal) =>
      http
        .get(
          `/projects/${encodeURIComponent(projectId)}/worktree-conflicts`,
          (v) => WorktreeConflictsSchema.parse(v),
          signal ? { signal } : undefined,
        )
        .catch((error: unknown) => {
          if (error instanceof ApiRequestError && error.status === 404) return null;
          throw error;
        }),
  };
}

export function mockWorktreeConflictsApi(): WorktreeConflictsApi {
  return {
    async list() {
      return { conflicts: [], truncated: false };
    },
  };
}
