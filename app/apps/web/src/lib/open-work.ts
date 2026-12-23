import { isWorkTaskSession, type Session, type WorkTask } from "@codeden/contracts";
import { ApiRequestError } from "./api/http";
import type { WorkTasksApi } from "./api/work-tasks-api";
import type { OpenWork } from "./work-tasks";

export interface WorkSource {
  readonly sessionId: string;
  readonly onlyTaskSession?: string;
}

export function sessionWorkSources(session: Session): WorkSource[] {
  if (isWorkTaskSession(session) && session.parentSessionId) {
    return [{ sessionId: session.parentSessionId, onlyTaskSession: session.id }];
  }
  return session.role === "pm" ? [{ sessionId: session.id }] : [];
}

export function projectWorkSources(
  sessions: readonly Session[],
  projectId: string,
  { includeArchived }: { includeArchived: boolean },
): WorkSource[] {
  const parents = sessions
    .filter((session) => session.projectId === projectId)
    .flatMap((session) => {
      if (session.role === "pm") {
        return includeArchived || !session.archivedAt ? [session.id] : [];
      }
      return includeArchived && isWorkTaskSession(session) && session.parentSessionId
        ? [session.parentSessionId]
        : [];
    });
  return [...new Set(parents)].map((sessionId) => ({ sessionId }));
}

const hasNoBoard = (error: unknown) => error instanceof ApiRequestError && error.status === 404;

export async function findOpenWork(
  api: WorkTasksApi | undefined,
  sources: readonly WorkSource[],
): Promise<OpenWork | null> {
  if (!api) return null;
  let unread = false;
  const found = await Promise.all(
    sources.map(async ({ sessionId, onlyTaskSession }): Promise<WorkTask[]> => {
      try {
        const { tasks } = await api.board(sessionId);
        return tasks.filter(
          (task) => task.canPause && (!onlyTaskSession || task.sessionId === onlyTaskSession),
        );
      } catch (error) {
        unread ||= !hasNoBoard(error);
        return [];
      }
    }),
  );
  const tasks = found.flat();
  return tasks.length > 0 || unread ? { tasks, unread, at: Date.now() } : null;
}
