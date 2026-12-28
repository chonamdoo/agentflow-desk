import { isSideChatSession, type Project, type Session, type Snapshot } from "@codeden/contracts";

export interface LastConversation {
  readonly projectId: string;
  readonly sessionId?: string | null;
}

export type ConversationTarget =
  | { readonly kind: "session"; readonly sessionId: string }
  | { readonly kind: "project"; readonly projectId: string };

const PROJECT_PATH = /^\/projects\/[^/]+(\/pm)?\/?$/;

function isOrchestratorConversation(session: Session): boolean {
  return !session.archivedAt && session.role === "orchestrator";
}

function isProjectConversation(session: Session): boolean {
  return (
    !session.archivedAt &&
    Boolean(session.projectId) &&
    session.role !== "orchestrator" &&
    !isSideChatSession(session) &&
    session.purpose !== "work_task"
  );
}

export function parseLastConversation(value: unknown): LastConversation | null {
  if (!value || typeof value !== "object") return null;
  const { projectId, sessionId } = value as Record<string, unknown>;
  if (typeof projectId !== "string" || !projectId) return null;
  return typeof sessionId === "string" || sessionId === null
    ? { projectId, sessionId }
    : { projectId };
}

export function visitedConversation({
  pathname,
  tab,
  project,
  session,
  last,
}: {
  readonly pathname: string;
  readonly tab?: string;
  readonly project?: Pick<Project, "id">;
  readonly session?: Session;
  readonly last: LastConversation | null;
}): LastConversation | null {
  if (session) {
    return session.projectId && isProjectConversation(session)
      ? { projectId: session.projectId, sessionId: session.id }
      : last;
  }
  if (!project) return last;
  if (PROJECT_PATH.test(pathname) && (tab === undefined || tab === "chat")) {
    return { projectId: project.id, sessionId: null };
  }
  return last?.projectId === project.id ? last : { projectId: project.id };
}

export function lastConversationTarget(
  snapshot: Pick<Snapshot, "projects" | "sessions">,
  last: LastConversation | null,
): ConversationTarget | null {
  const projects = snapshot.projects.filter((project) => !project.archivedAt);
  const conversations = snapshot.sessions
    .filter(
      (session) =>
        isProjectConversation(session) &&
        projects.some((project) => project.id === session.projectId),
    )
    .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt));
  const recent = conversations.filter((session) => session.role !== "worker");
  const remembered = projects.find((project) => project.id === last?.projectId);
  const projectId = remembered?.id ?? recent[0]?.projectId ?? projects[0]?.id;
  if (!projectId) {
    const orchestrator = snapshot.sessions
      .filter(isOrchestratorConversation)
      .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))[0];
    return orchestrator ? { kind: "session", sessionId: orchestrator.id } : null;
  }
  if (remembered && last?.sessionId === null) return { kind: "project", projectId };
  const session =
    conversations.find((item) => item.projectId === projectId && item.id === last?.sessionId) ??
    recent.find((item) => item.projectId === projectId);
  return session && session.role !== "pm"
    ? { kind: "session", sessionId: session.id }
    : { kind: "project", projectId };
}
