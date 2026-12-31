import type { ArchivedSessionsPage, EventEnvelope, Session, Snapshot } from "@codeden/contracts";
import { type InfiniteData, type QueryClient, useInfiniteQuery } from "@tanstack/react-query";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useClient } from "./api";
import { normalizeAccountFailoverProvider } from "./api/provider-accounts-api";
import { sessionRecordKey, snapshotKey } from "./queries";

/** A project's archived sessions, a page at a time (the project home's Archived list). */
export const archivedSessionsKey = (projectId: string) => ["archived-sessions", projectId] as const;

/**
 * A project's archived sessions (its agents and its PM's earlier conversations), most recently
 * archived first, paged from the server: the snapshot carries only the recent ones (§6).
 */
export function useArchivedSessions(projectId: string) {
  const client = useClient();
  return useInfiniteQuery({
    queryKey: archivedSessionsKey(projectId),
    queryFn: ({ pageParam }) =>
      client.listArchivedSessions(projectId, pageParam ? { cursor: pageParam } : {}),
    initialPageParam: null as string | null,
    getNextPageParam: (last: ArchivedSessionsPage) => last.nextCursor,
  });
}

export function withSnapshotProjectId(queryClient: QueryClient, env: EventEnvelope): EventEnvelope {
  if (env.type !== "session.archived" && env.type !== "session.deleted") return env;
  const { sessionId } = env.payload;
  const snapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
  const known =
    snapshot?.sessions.find((s) => s.id === sessionId) ??
    queryClient.getQueryData<Session>(sessionRecordKey(sessionId));
  if (env.type === "session.archived") {
    if (!known) return env;
    const { projectId } = known;
    return {
      ...env,
      payload: { ...env.payload, projectId, session: { ...env.payload.session, projectId } },
    };
  }
  const { projectId } = env.payload;
  const listed = [...(snapshot?.projects ?? []), ...(snapshot?.af?.projects ?? [])].some(
    (p) => p.id === projectId,
  );
  return {
    ...env,
    payload: { ...env.payload, projectId: known ? known.projectId : listed ? projectId : null },
  };
}

/**
 * Keep the session queries outside the snapshot in step with a live session event: the copy of
 * a session fetched by id (`useSessionLookup`) takes the new one, and a project's archived list
 * reloads when a session in it changes or another one is archived.
 */
export function syncSessionQueries(
  queryClient: QueryClient,
  env: EventEnvelope,
  prevSession?: Session,
): void {
  if (env.type === "project.rekeyed") {
    void queryClient.resetQueries({ queryKey: ["search", "transcripts"] });
    void queryClient.invalidateQueries({ queryKey: archivedSessionsKey(env.payload.fromId) });
    void queryClient.invalidateQueries({ queryKey: archivedSessionsKey(env.payload.toId) });
    return;
  }
  if (env.type === "session.deleted") {
    const { sessionId } = env.payload;
    queryClient.removeQueries({ queryKey: sessionRecordKey(sessionId) });
    queryClient.removeQueries({ queryKey: ["session", sessionId] });
    queryClient.removeQueries({ queryKey: ["session-detail", sessionId] });
    void queryClient.resetQueries({ queryKey: ["search", "transcripts"] });
    const projectId = prevSession?.projectId ?? env.payload.projectId;
    void queryClient.invalidateQueries({
      queryKey: projectId ? archivedSessionsKey(projectId) : ["archived-sessions"],
    });
    if (!prevSession) void queryClient.invalidateQueries({ queryKey: snapshotKey });
    return;
  }
  if (
    env.type !== "session.created" &&
    env.type !== "session.updated" &&
    env.type !== "session.archived"
  ) {
    return;
  }
  const { session } = env.payload;
  const record = sessionRecordKey(session.id);
  const existingRecord = queryClient.getQueryData<Session>(record);
  const previous = prevSession ?? existingRecord;
  if (existingRecord) queryClient.setQueryData(record, session);
  const hostLoginDropped =
    (env.type === "session.updated" || env.type === "session.archived") &&
    previous?.hostLoginInUse === true &&
    session.hostLoginInUse !== true &&
    session.accountId == null &&
    normalizeAccountFailoverProvider(previous.provider) ===
      normalizeAccountFailoverProvider(session.provider);
  if (hostLoginDropped) {
    if (prevSession) void queryClient.invalidateQueries({ queryKey: snapshotKey });
    if (existingRecord) void queryClient.invalidateQueries({ queryKey: record });
  }
  if (
    (env.type === "session.updated" || env.type === "session.archived") &&
    (!previous ||
      previous.archivedAt !== session.archivedAt ||
      previous.projectId !== session.projectId ||
      previous.role !== session.role)
  ) {
    void queryClient.resetQueries({ queryKey: ["search", "transcripts"] });
  }
  if (
    (env.type === "session.updated" || env.type === "session.archived") &&
    (!previous ||
      previous.status !== session.status ||
      previous.archivedAt !== session.archivedAt ||
      previous.rootThreadId !== session.rootThreadId ||
      previous.accountId !== session.accountId ||
      previous.model !== session.model ||
      previous.provider !== session.provider ||
      useTranscriptsStore.getState().byId[session.id]?.limitResume?.state === "scheduled" ||
      useTranscriptsStore.getState().byId[session.id]?.limitNotification?.state === "scheduled")
  ) {
    void queryClient.invalidateQueries({ queryKey: ["session", session.id] });
  }
  if (!session.projectId || session.role === "orchestrator") return;
  const key = archivedSessionsKey(session.projectId);
  const list = queryClient.getQueryData<InfiniteData<ArchivedSessionsPage>>(key);
  if (!list) return;
  const listed = list.pages.some((p) => p.sessions.some((s) => s.id === session.id));
  if (listed || session.archivedAt) void queryClient.invalidateQueries({ queryKey: key });
}
