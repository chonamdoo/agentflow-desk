import {
  type EventEnvelope,
  type Project,
  type Session,
  type Snapshot,
  sortProjects,
} from "@codeden/contracts";
import { withOrder } from "./project-order";

function upsert<T extends { id: string }>(list: T[], next: T): T[] {
  const i = list.findIndex((x) => x.id === next.id);
  if (i === -1) return [...list, next];
  const copy = [...list];
  copy[i] = next;
  return copy;
}

/** The snapshot lists active projects only, in the canonical order (§13). */
function upsertProject(list: Project[], project: Project): Project[] {
  if (project.archivedAt !== null) return list.filter((p) => p.id !== project.id);
  return sortProjects(upsert(list, project));
}

/**
 * Move a project's archived session count (its agents and its PM's earlier conversations) by
 * `delta`; projects at zero are left out.
 */
function shiftArchivedCount(
  counts: Record<string, number>,
  projectId: string | null,
  delta: number,
): Record<string, number> {
  if (delta === 0 || !projectId) return counts;
  const { [projectId]: current = 0, ...rest } = counts;
  const next = Math.max(0, current + delta);
  return next > 0 ? { ...rest, [projectId]: next } : rest;
}

/**
 * Apply a session event. The snapshot holds every session that isn't archived plus the recently
 * archived ones, so an update for a session it doesn't have is for one archived before that:
 * it stays out (nothing is copied) unless it was unarchived. The archived counts follow.
 */
function applySession(
  snap: Snapshot,
  session: Session,
  created: boolean,
  originalProjectId?: string,
): Pick<Snapshot, "sessions" | "archivedSessionCounts"> {
  const prev = snap.sessions.find((s) => s.id === session.id);
  if (!prev && !created && session.archivedAt) {
    return { sessions: snap.sessions, archivedSessionCounts: snap.archivedSessionCounts };
  }
  const wasArchived = prev ? Boolean(prev.archivedAt) : !created;
  const delta = Number(Boolean(session.archivedAt)) - Number(wasArchived);
  const counts = snap.archivedSessionCounts;
  const archivedProjectId =
    prev?.projectId ??
    (originalProjectId && Object.hasOwn(counts, originalProjectId)
      ? originalProjectId
      : session.projectId);
  const nextSession =
    originalProjectId && prev?.archivedAt && session.archivedAt
      ? { ...session, projectId: prev.projectId }
      : session;
  return {
    sessions: upsert(snap.sessions, nextSession),
    archivedSessionCounts:
      session.role !== "orchestrator"
        ? shiftArchivedCount(counts, delta < 0 ? archivedProjectId : session.projectId, delta)
        : counts,
  };
}

function clearRoleSession(
  roleSessions: Snapshot["roleSessions"],
  sessionId: string,
  role: Session["role"],
  projectId: string | null,
): Snapshot["roleSessions"] {
  if (!roleSessions) return roleSessions;
  if (role === "orchestrator" && roleSessions.orchestrator === sessionId) {
    return { ...roleSessions, orchestrator: null };
  }
  if (role === "pm" && projectId && roleSessions.pms[projectId] === sessionId) {
    const { [projectId]: _removed, ...restPms } = roleSessions.pms;
    return { ...roleSessions, pms: restPms };
  }
  return roleSessions;
}

function clearArchivedRoleSession(
  roleSessions: Snapshot["roleSessions"],
  session: Session,
): Snapshot["roleSessions"] {
  if (!roleSessions || !session.archivedAt) return roleSessions;
  return clearRoleSession(roleSessions, session.id, session.role, session.projectId);
}

export function withDeletedSession(snap: Snapshot, sessionId: string): Snapshot {
  const prev = snap.sessions.find((s) => s.id === sessionId);
  if (!prev) return snap;
  const sessions = snap.sessions.filter((s) => s.id !== sessionId);
  const archivedSessionCounts =
    prev.archivedAt && prev.role !== "orchestrator"
      ? shiftArchivedCount(snap.archivedSessionCounts, prev.projectId, -1)
      : snap.archivedSessionCounts;
  const roleSessions = clearRoleSession(snap.roleSessions, prev.id, prev.role, prev.projectId);
  return {
    ...snap,
    sessions,
    archivedSessionCounts,
    ...(roleSessions !== snap.roleSessions ? { roleSessions } : {}),
  };
}

export function withArchivedSession(
  snap: Snapshot,
  sessionId: string,
  patch: Partial<Session> & { archivedAt: string },
): Snapshot {
  const prev = snap.sessions.find((s) => s.id === sessionId);
  if (!prev) return snap;
  const nextSession: Session = { ...prev, ...patch };
  const applied = applySession(snap, nextSession, false);
  const roleSessions = clearArchivedRoleSession(snap.roleSessions, nextSession);
  return {
    ...snap,
    sessions: applied.sessions,
    archivedSessionCounts: applied.archivedSessionCounts,
    ...(roleSessions !== snap.roleSessions ? { roleSessions } : {}),
  };
}

/**
 * Add a project the UI just created, unless its `project.created` event got there first (that
 * copy is the server's latest). The event still applies when it arrives: the seq is unchanged.
 */
export function withCreatedProject(snap: Snapshot, project: Project): Snapshot {
  if (snap.af || snap.projects.some((p) => p.id === project.id)) return snap;
  return { ...snap, projects: upsertProject(snap.projects, project) };
}

/**
 * Apply a domain event (project/session/inbox/automation/settings) to the app snapshot.
 * Agent events are ignored here; they go to the transcript store.
 */
export function applyDomainEvent(snap: Snapshot, env: EventEnvelope): Snapshot {
  if (env.seq <= snap.seq) return snap;
  const next: Snapshot = { ...snap, seq: env.seq };
  switch (env.type) {
    case "project.created":
    case "project.updated": {
      const isAfMode = snap.af !== undefined;
      if (isAfMode) {
        const matchingAf = snap.af?.projects?.find((p) => p.id === env.payload.project.id);
        if (matchingAf) {
          const idx = snap.projects.findIndex((p) => p.id === matchingAf.id);
          if (idx !== -1) {
            const copy = [...snap.projects];
            copy[idx] = {
              ...env.payload.project,
              id: matchingAf.id,
              path: matchingAf.path,
            };
            next.projects = copy;
          }
        }
      } else {
        next.projects = upsertProject(snap.projects, env.payload.project);
      }
      break;
    }
    case "project.rekeyed": {
      const { fromId, toId, path } = env.payload;
      if (snap.af !== undefined) {
        const matchingAf = snap.af.projects?.find((p) => p.id === toId);
        const alreadyHasTarget = snap.projects.some((p) => p.id === toId);
        if (matchingAf && !alreadyHasTarget) {
          next.projects = snap.projects.map((p) =>
            p.id === fromId ? { ...p, id: matchingAf.id, path: matchingAf.path } : p,
          );
        } else {
          next.projects = snap.projects.filter((p) => p.id !== fromId);
        }
      } else {
        const alreadyHasTarget = snap.projects.some((p) => p.id === toId);
        if (alreadyHasTarget) {
          next.projects = sortProjects(
            snap.projects
              .filter((p) => p.id !== fromId)
              .map((p) => (p.id === toId && path ? { ...p, path } : p)),
          );
        } else {
          next.projects = sortProjects(
            snap.projects.map((p) =>
              p.id === fromId ? { ...p, id: toId, ...(path ? { path } : {}) } : p,
            ),
          );
        }
      }
      next.sessions = snap.sessions.map((s) =>
        s.projectId === fromId || s.scope?.projectId === fromId
          ? {
              ...s,
              projectId: s.projectId === fromId ? toId : s.projectId,
              scope: s.scope?.projectId === fromId ? { ...s.scope, projectId: toId } : s.scope,
            }
          : s,
      );
      if (fromId in snap.archivedSessionCounts) {
        const { [fromId]: moved = 0, ...rest } = snap.archivedSessionCounts;
        const combined = (rest[toId] ?? 0) + moved;
        next.archivedSessionCounts = combined > 0 ? { ...rest, [toId]: combined } : rest;
      }
      next.inbox = snap.inbox.map((item) =>
        item.projectId === fromId ? { ...item, projectId: toId } : item,
      );
      break;
    }
    case "project.archived": {
      const archivedId = env.payload.projectId;
      next.projects = snap.projects.filter((p) => p.id !== archivedId);
      if (snap.af) {
        next.af = {
          ...snap.af,
          projects: snap.af.projects.filter((p) => p.id !== archivedId),
        };
      }
      break;
    }
    case "projects.reordered": {
      const isAfMode = snap.af !== undefined;
      if (!isAfMode) {
        next.projects = withOrder(snap.projects, env.payload.projectIds);
      }
      break;
    }
    case "session.created":
    case "session.updated":
    case "session.archived": {
      const session = env.payload.session;
      const applied = applySession(
        snap,
        session,
        env.type === "session.created",
        env.type === "session.updated" ? env.payload.originalProjectId : undefined,
      );
      next.sessions = applied.sessions;
      next.archivedSessionCounts = applied.archivedSessionCounts;
      if (env.type === "session.created" && !session.archivedAt) {
        if (session.role === "orchestrator") {
          next.roleSessions = {
            orchestrator: session.id,
            pms: snap.roleSessions?.pms ?? {},
          };
        } else if (session.role === "pm" && session.projectId) {
          next.roleSessions = {
            orchestrator: snap.roleSessions?.orchestrator ?? null,
            pms: {
              ...(snap.roleSessions?.pms ?? {}),
              [session.projectId]: session.id,
            },
          };
        }
      } else if (
        (env.type === "session.updated" || env.type === "session.archived") &&
        session.archivedAt
      ) {
        next.roleSessions = clearArchivedRoleSession(snap.roleSessions, session);
      }
      break;
    }
    case "session.deleted": {
      const deletedId = env.payload.sessionId;
      const prev = snap.sessions.find((s) => s.id === deletedId);
      if (prev) {
        next.sessions = snap.sessions.filter((s) => s.id !== deletedId);
        if (prev.archivedAt && prev.role !== "orchestrator") {
          next.archivedSessionCounts = shiftArchivedCount(
            snap.archivedSessionCounts,
            prev.projectId ?? env.payload.projectId ?? null,
            -1,
          );
        }
        next.roleSessions = clearRoleSession(snap.roleSessions, prev.id, prev.role, prev.projectId);
      }
      break;
    }
    case "inbox.created":
    case "inbox.updated":
      next.inbox = upsert(snap.inbox, env.payload.item);
      break;
    case "automation.saved":
      next.automations = upsert(snap.automations, env.payload.automation);
      break;
    case "automation.deleted":
      next.automations = snap.automations.filter((a) => a.id !== env.payload.automationId);
      break;
    case "settings.updated":
      next.settings = env.payload.settings;
      break;
    case "host.mode_changed":
      next.hostMode = env.payload.mode;
      break;
    default:
      break;
  }
  return next;
}
