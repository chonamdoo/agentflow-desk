import { CAPABILITY_UNAVAILABLE_CODE, isWorkTaskSession, type Session } from "@codeden/contracts";
import { ApiRequestError } from "./api/http";
import type { WorkTasksApi } from "./api/work-tasks-api";
import type { OpenTask, OpenWork } from "./work-tasks";

export interface WorkSource {
  readonly sessionId: string;
  readonly onlyTaskSession?: string;
  readonly archived?: boolean;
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
  const open = new Set(sessions.filter((s) => !s.archivedAt).map((s) => s.id));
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
  return [...new Set(parents)].map((sessionId) => ({ sessionId, archived: !open.has(sessionId) }));
}

const hasNoBoard = (error: unknown) =>
  error instanceof ApiRequestError &&
  (error.status === 404 || error.code === CAPABILITY_UNAVAILABLE_CODE);

export async function findOpenWork(
  api: WorkTasksApi | undefined,
  sources: readonly WorkSource[],
): Promise<OpenWork | null> {
  if (!api) return null;
  let unread = false;
  const found = await Promise.all(
    sources.map(async ({ sessionId, onlyTaskSession, archived }): Promise<OpenTask[]> => {
      try {
        const { tasks } = await api.board(sessionId);
        return tasks
          .filter(
            (task) => task.canPause && (!onlyTaskSession || task.sessionId === onlyTaskSession),
          )
          .map((task) => ({ ...task, fromArchivedChat: archived }));
      } catch (error) {
        unread ||= !hasNoBoard(error);
        return [];
      }
    }),
  );
  const tasks = found.flat();
  return tasks.length > 0 || unread ? { tasks, unread, at: Date.now() } : null;
}
