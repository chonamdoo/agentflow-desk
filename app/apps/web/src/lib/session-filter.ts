import { isSideChatSession, type Session, type Snapshot } from "@codeden/contracts";
import { isWorkTaskSession } from "@/lib/pm-work-tasks";

export type SessionView = "active" | "archived";

export function isWorkSession(session: Pick<Session, "role">): boolean {
  return session.role === "agent" || session.role === "worker";
}

export function isActiveConversation(
  session: Pick<Session, "role" | "archivedAt" | "forkedFrom" | "purpose" | "pinnedAt">,
): boolean {
  const eligibleRole =
    session.role === "agent" ||
    session.role === "pm" ||
    (session.role === "worker" && Boolean(session.pinnedAt));
  return (
    eligibleRole &&
    !session.archivedAt &&
    !isSideChatSession(session) &&
    !isWorkTaskSession(session)
  );
}

/**
 * A project's active agent sessions, most recently updated first. Archived ones are paged from
 * the server (`useArchivedSessions`): the snapshot carries only the recent ones.
 */
export function isSessionPinned(session: Pick<Session, "pinnedAt" | "archivedAt">): boolean {
  return Boolean(session.pinnedAt) && !session.archivedAt;
}

export function comparePinnedSessions(
  a: Pick<Session, "id" | "pinnedAt">,
  b: Pick<Session, "id" | "pinnedAt">,
): number {
  const aMs = a.pinnedAt ? Date.parse(a.pinnedAt) : 0;
  const bMs = b.pinnedAt ? Date.parse(b.pinnedAt) : 0;
  if (aMs !== bMs) return bMs - aMs;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

export function sortSessionsPinnedFirst(sessions: readonly Session[]): Session[] {
  return [...sessions].sort((a, b) => {
    const aPinned = isSessionPinned(a);
    const bPinned = isSessionPinned(b);
    if (aPinned && bPinned) return comparePinnedSessions(a, b);
    if (aPinned !== bPinned) return aPinned ? -1 : 1;
    return Date.parse(b.updatedAt) - Date.parse(a.updatedAt);
  });
}

export function activeSessions(sessions: readonly Session[], projectId: string): Session[] {
  return sortSessionsPinnedFirst(
    sessions.filter(
      (s) =>
        s.projectId === projectId && s.role === "agent" && !s.archivedAt && !isWorkTaskSession(s),
    ),
  );
}

/** How many of a project's agent sessions are active and archived. */
export function sessionCounts(
  snapshot: Pick<Snapshot, "sessions" | "archivedSessionCounts">,
  projectId: string,
): Record<SessionView, number> {
  return {
    active: activeSessions(snapshot.sessions, projectId).length,
    archived: snapshot.archivedSessionCounts[projectId] ?? 0,
  };
}
