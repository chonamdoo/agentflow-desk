import type { Session, Snapshot } from "@codeden/contracts";
import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import { type CodeDenClient, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import {
  type ConnectionResponseGuard,
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { lastTurnId } from "@/lib/usage-limit";
import { useLayoutStore } from "@/stores/layout";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";

const unconfirmedKey = (id: string) => ["session-account-unconfirmed", id] as const;
const inFlightAccountSwitches = new WeakMap<QueryClient, Map<string, AccountSwitchOrigin>>();

export interface AccountSwitchOrigin {
  readonly sessionId: string;
  readonly askedFrom: string;
  readonly startedShellSessionId: string | null;
  readonly startedRightSessionId: string | null;
  readonly startedSideChatSessionId: string | null;
  readonly connection: ConnectionResponseGuard;
}

interface AccountSwitchVars<M> {
  readonly accountId: string;
  readonly origin: AccountSwitchOrigin;
  readonly meta: M;
}

function switchLockKey(sessionId: string, guard: ConnectionResponseGuard): string {
  return JSON.stringify([guard.hostInstanceId, guard.accountScope, guard.authEpoch, sessionId]);
}

export function captureAccountSwitchOrigin(sessionId: string): AccountSwitchOrigin {
  const layout = useLayoutStore.getState();
  return {
    sessionId,
    askedFrom:
      typeof window !== "undefined" ? window.location.pathname + window.location.search : "",
    startedShellSessionId: layout.shellSessionId,
    startedRightSessionId: layout.activeRightSessionId,
    startedSideChatSessionId: layout.sideChat?.sessionId ?? null,
    connection: captureConnectionResponseGuard(),
  };
}

export function isAccountSwitchOriginCurrent(origin: AccountSwitchOrigin): boolean {
  if (!isConnectionResponseGuardCurrent(origin.connection)) return false;
  if (
    typeof window !== "undefined" &&
    window.location.pathname + window.location.search !== origin.askedFrom
  ) {
    return false;
  }
  const layout = useLayoutStore.getState();
  if (layout.shellSessionId !== origin.startedShellSessionId) return false;
  if (layout.activeRightSessionId !== origin.startedRightSessionId) return false;
  if (
    origin.startedSideChatSessionId === origin.sessionId &&
    (layout.sideChat?.sessionId ?? null) !== origin.startedSideChatSessionId
  ) {
    return false;
  }
  return true;
}

function claimAccountSwitch(queryClient: QueryClient, origin: AccountSwitchOrigin): boolean {
  let active = inFlightAccountSwitches.get(queryClient);
  if (!active) {
    active = new Map();
    inFlightAccountSwitches.set(queryClient, active);
  }
  const key = switchLockKey(origin.sessionId, origin.connection);
  if (active.has(key)) return false;
  active.set(key, origin);
  return true;
}

function releaseAccountSwitch(queryClient: QueryClient, origin: AccountSwitchOrigin): void {
  const active = inFlightAccountSwitches.get(queryClient);
  if (!active) return;
  const key = switchLockKey(origin.sessionId, origin.connection);
  if (active.get(key) === origin) {
    active.delete(key);
  }
}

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

export async function confirmAccount(
  client: CodeDenClient,
  queryClient: QueryClient,
  id: string,
  guard: ConnectionResponseGuard = captureConnectionResponseGuard(),
) {
  try {
    const [latest] = await client.getSessions([id]);
    if (!isConnectionResponseGuardCurrent(guard)) return null;
    if (!latest || latest.id !== id) throw new Error("세션을 다시 열어 주세요.");
    applySession(queryClient, latest);
    return latest;
  } catch (error) {
    if (isConnectionResponseGuardCurrent(guard)) {
      queryClient.setQueryData(unconfirmedKey(id), true);
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: sessionRecordKey(id) });
    }
    throw error;
  }
}

export async function switchAccount(
  client: CodeDenClient,
  queryClient: QueryClient,
  sessionId: string,
  accountId: string,
  origin: AccountSwitchOrigin = captureAccountSwitchOrigin(sessionId),
) {
  let updated: Session;
  try {
    updated = await client.setSessionAccount(sessionId, accountId);
  } catch (error) {
    if (isConnectionResponseGuardCurrent(origin.connection)) {
      await confirmAccount(client, queryClient, sessionId, origin.connection);
    }
    throw error;
  }
  if (!isConnectionResponseGuardCurrent(origin.connection)) {
    return updated;
  }
  if (updated.id === sessionId) {
    applySession(queryClient, updated);
    const turnId = lastTurnId(useTranscriptsStore.getState().byId[sessionId]);
    if (turnId) useSessionLimitsStore.getState().markSwitched(sessionId, turnId);
    await confirmAccount(client, queryClient, sessionId, origin.connection);
  } else {
    addSession(queryClient, updated);
  }
  return updated;
}

export function useAccountSwitch<M = undefined>({
  sessionId,
  beforeSwitch,
  onNewSession,
  onSameSession,
  onError,
}: {
  sessionId: string;
  beforeSwitch?: (meta: M) => void;
  onNewSession: (meta: M) => { title: string; description?: string };
  onSameSession: (targetSessionId: string, accountId: string, meta: M) => void;
  onError: (error: Error, targetSessionId: string, meta: M) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { t } = useI18n();
  const mutation = useMutation({
    scope: { id: `session-options-${sessionId}` },
    mutationKey: ["session-account", sessionId],
    networkMode: "always",
    retry: false,
    mutationFn: async ({ accountId, origin, meta }: AccountSwitchVars<M>) => {
      if (!isConnectionResponseGuardCurrent(origin.connection)) {
        throw new Error("Connection scope changed before account switch");
      }
      beforeSwitch?.(meta);
      return switchAccount(client, queryClient, origin.sessionId, accountId, origin);
    },
    onSuccess: (updated, { accountId, origin, meta }) => {
      if (!isConnectionResponseGuardCurrent(origin.connection)) return;
      if (updated.id !== origin.sessionId) {
        if (!isAccountSwitchOriginCurrent(origin)) {
          toast.success(t("limit.started"), {
            description: t("limit.startedKeptHint"),
            action: {
              label: t("limit.open"),
              onClick: () => {
                if (!isConnectionResponseGuardCurrent(origin.connection)) return;
                void navigate({ to: "/sessions/$sessionId", params: { sessionId: updated.id } });
              },
            },
          });
          return;
        }
        const notice = onNewSession(meta);
        toast.success(
          notice.title,
          notice.description ? { description: notice.description } : undefined,
        );
        void navigate({ to: "/sessions/$sessionId", params: { sessionId: updated.id } });
        return;
      }
      onSameSession(origin.sessionId, accountId, meta);
    },
    onError: (error, { origin, meta }) => {
      if (!isConnectionResponseGuardCurrent(origin.connection)) return;
      onError(error, origin.sessionId, meta);
    },
  });
  const start = (accountId: string, meta: M) => {
    const origin = captureAccountSwitchOrigin(sessionId);
    if (!claimAccountSwitch(queryClient, origin)) return false;
    let pending: Promise<Session>;
    try {
      pending = mutation.mutateAsync({ accountId, origin, meta });
    } catch (error) {
      releaseAccountSwitch(queryClient, origin);
      throw error;
    }
    void pending
      .then(undefined, () => undefined)
      .finally(() => {
        releaseAccountSwitch(queryClient, origin);
      });
    return true;
  };
  return {
    isPending: mutation.isPending,
    start,
  };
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
      const guard = captureConnectionResponseGuard();
      const latest = await confirmAccount(client, queryClient, id, guard);
      if (!latest) return queryClient.getQueryData<boolean>(unconfirmedKey(id)) === true;
      return false;
    },
  });
}
