import type { Session, Snapshot } from "@codeden/contracts";
import { type QueryClient, useQuery, useQueryClient } from "@tanstack/react-query";
import { type CodeDenClient, useClient } from "@/lib/api";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import { lastTurnId } from "@/lib/usage-limit";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";

const unconfirmedKey = (id: string) => ["session-account-unconfirmed", id] as const;

export function applySession(queryClient: QueryClient, updated: Session) {
  const replace = (current: Session) =>
    current.id === updated.id && current.updatedAt <= updated.updatedAt ? updated : current;
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
    s ? { ...s, sessions: s.sessions.map(replace) } : s,
  );
  queryClient.setQueryData<Session | null>(
    sessionRecordKey(updated.id),
    (current) => current && replace(current),
  );
}

function addSession(queryClient: QueryClient, session: Session) {
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
    s
      ? {
          ...s,
          sessions: s.sessions.some((entry) => entry.id === session.id)
            ? s.sessions.map((entry) => (entry.id === session.id ? session : entry))
            : [session, ...s.sessions],
        }
      : s,
  );
  queryClient.setQueryData<Session | null>(sessionRecordKey(session.id), session);
}

export function isAccountUnconfirmed(queryClient: QueryClient, id: string) {
  return queryClient.getQueryData<boolean>(unconfirmedKey(id)) === true;
}

export async function confirmAccount(client: CodeDenClient, queryClient: QueryClient, id: string) {
  try {
    const [latest] = await client.getSessions([id]);
    if (!latest || latest.id !== id) throw new Error("세션을 다시 열어 주세요.");
    applySession(queryClient, latest);
    return latest;
  } catch (error) {
    queryClient.setQueryData(unconfirmedKey(id), true);
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
    void queryClient.invalidateQueries({ queryKey: sessionRecordKey(id) });
    throw error;
  }
}

export async function switchAccount(
  client: CodeDenClient,
  queryClient: QueryClient,
  sessionId: string,
  accountId: string,
) {
  let updated: Session;
  try {
    updated = await client.setSessionAccount(sessionId, accountId);
  } catch (error) {
    await confirmAccount(client, queryClient, sessionId);
    throw error;
  }
  if (updated.id === sessionId) {
    applySession(queryClient, updated);
    const turnId = lastTurnId(useTranscriptsStore.getState().byId[sessionId]);
    if (turnId) useSessionLimitsStore.getState().markSwitched(sessionId, turnId);
    await confirmAccount(client, queryClient, sessionId);
  } else {
    addSession(queryClient, updated);
  }
  return updated;
}

export function useAccountRecovery(id: string) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useQuery({
    queryKey: unconfirmedKey(id),
    enabled: false,
    gcTime: Infinity,
    retry: false,
    networkMode: "always",
    queryFn: async () => {
      await confirmAccount(client, queryClient, id);
      return false;
    },
  });
}
