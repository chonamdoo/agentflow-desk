import type { Session, Snapshot } from "@codeden/contracts";
import {
  type QueryClient,
  useIsMutating,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import { type CodeDenClient, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import { isViewingSession } from "@/lib/session-actions";
import {
  type ConnectionResponseGuard,
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { lastTurnId } from "@/lib/usage-limit";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";

const unconfirmedKey = (id: string) => ["session-account-unconfirmed", id] as const;
const inFlightAccountSwitches = new WeakMap<QueryClient, Map<string, Set<AccountSwitchOrigin>>>();

interface HostScopeState {
  period: number;
  hostId: string | null;
  scope: string;
}

const hostScopeByClient = new WeakMap<QueryClient, HostScopeState>();

export interface AccountSwitchConnectionGuard extends ConnectionResponseGuard {
  readonly connectionPeriod: number;
}

export interface AccountSwitchOrigin {
  readonly sessionId: string;
  readonly askedFrom: string;
  readonly startedShellSessionId: string | null;
  readonly startedRightSessionId: string | null;
  readonly startedSideChatSessionId: string | null;
  readonly startedSideChatOnScreen: boolean;
  readonly connection: AccountSwitchConnectionGuard;
}

interface AccountSwitchVars<M> {
  readonly accountId: string;
  readonly origin: AccountSwitchOrigin;
  readonly meta: M;
}

function captureAccountSwitchConnectionGuard(): AccountSwitchConnectionGuard {
  return {
    ...captureConnectionResponseGuard(),
    connectionPeriod: useConnectionStore.getState().connectionPeriod,
  };
}

function isAccountSwitchConnectionCurrent(guard: AccountSwitchConnectionGuard): boolean {
  const conn = useConnectionStore.getState();
  if (guard.hostInstanceId === null) {
    if (conn.connectionPeriod !== guard.connectionPeriod) return false;
    const comparable =
      conn.hostInstanceId !== null ? { ...guard, hostInstanceId: conn.hostInstanceId } : guard;
    return isConnectionResponseGuardCurrent(comparable);
  }
  return isConnectionResponseGuardCurrent(guard);
}

function sameSwitchConnection(
  a: AccountSwitchConnectionGuard,
  b: AccountSwitchConnectionGuard,
): boolean {
  if (a.accountScope !== b.accountScope || a.authEpoch !== b.authEpoch) return false;
  if (a.hostInstanceId === null || b.hostInstanceId === null) {
    return a.connectionPeriod === b.connectionPeriod;
  }
  return a.hostInstanceId === b.hostInstanceId;
}

function comparableLocation(sessionId: string, shellSessionId: string | null): string {
  if (typeof window === "undefined") return "";
  const { pathname, search } = window.location;
  if (
    isViewingSession(pathname, sessionId) ||
    (shellSessionId !== null && isViewingSession(pathname, shellSessionId))
  ) {
    return pathname;
  }
  return pathname + search;
}

function resolveStableHostScope(
  queryClient: QueryClient,
  hostInstanceId: string | null,
  connectionPeriod: number,
): string {
  const prev = hostScopeByClient.get(queryClient);
  if (!prev) {
    const scope =
      hostInstanceId === null ? `pending:${connectionPeriod}` : `host:${hostInstanceId}`;
    hostScopeByClient.set(queryClient, {
      period: connectionPeriod,
      hostId: hostInstanceId,
      scope,
    });
    return scope;
  }
  if (hostInstanceId !== null && hostInstanceId === prev.hostId) {
    prev.period = connectionPeriod;
    return prev.scope;
  }
  if (connectionPeriod === prev.period && prev.hostId === null && hostInstanceId !== null) {
    prev.hostId = hostInstanceId;
    return prev.scope;
  }
  const scope = hostInstanceId === null ? `pending:${connectionPeriod}` : `host:${hostInstanceId}`;
  prev.period = connectionPeriod;
  prev.hostId = hostInstanceId;
  prev.scope = scope;
  return scope;
}

function connectionScopeKey(queryClient: QueryClient): string {
  const { hostInstanceId, accountScope, authEpoch, connectionPeriod } =
    captureAccountSwitchConnectionGuard();
  const hostScope = resolveStableHostScope(queryClient, hostInstanceId, connectionPeriod);
  return JSON.stringify([hostScope, accountScope, authEpoch]);
}

function useConnectionGuardRevision(): void {
  useConnectionStore(
    (s) =>
      `${s.hostInstanceId ?? ""}\0${s.accountScope ?? ""}\0${s.connectionPeriod}\0${s.auth}\0${s.hostOriginExpired}`,
  );
  useComposerDraftAuthEpoch();
}

export function useSessionOptionsKeys(sessionId: string): {
  readonly scope: { id: string };
  readonly mutationKey: readonly [string, string, string];
} {
  const queryClient = useQueryClient();
  useConnectionGuardRevision();
  const scopeKey = connectionScopeKey(queryClient);
  return {
    scope: { id: `session-options-${sessionId}-${scopeKey}` },
    mutationKey: ["session-options", sessionId, scopeKey],
  };
}

export function useIsSwitchingAccount(sessionId: string): boolean {
  const queryClient = useQueryClient();
  useConnectionGuardRevision();
  const scopeKey = connectionScopeKey(queryClient);
  return (
    useIsMutating({
      mutationKey: ["session-account", sessionId, scopeKey],
      predicate: (mutation) => {
        const vars = mutation.state.variables as Partial<AccountSwitchVars<unknown>> | undefined;
        return vars?.origin ? isAccountSwitchConnectionCurrent(vars.origin.connection) : true;
      },
    }) > 0
  );
}

export function captureAccountSwitchOrigin(sessionId: string): AccountSwitchOrigin {
  const layout = useLayoutStore.getState();
  return {
    sessionId,
    askedFrom: comparableLocation(sessionId, layout.shellSessionId),
    startedShellSessionId: layout.shellSessionId,
    startedRightSessionId: layout.activeRightSessionId,
    startedSideChatSessionId: layout.sideChat?.sessionId ?? null,
    startedSideChatOnScreen: layout.sideChatOnScreen,
    connection: captureAccountSwitchConnectionGuard(),
  };
}

export function isAccountSwitchOriginCurrent(origin: AccountSwitchOrigin): boolean {
  if (!isAccountSwitchConnectionCurrent(origin.connection)) return false;
  if (
    typeof window !== "undefined" &&
    comparableLocation(origin.sessionId, origin.startedShellSessionId) !== origin.askedFrom
  ) {
    return false;
  }
  const layout = useLayoutStore.getState();
  if (layout.shellSessionId !== origin.startedShellSessionId) return false;
  if (layout.activeRightSessionId !== origin.startedRightSessionId) return false;
  if ((layout.sideChat?.sessionId ?? null) !== origin.startedSideChatSessionId) return false;
  if (layout.sideChatOnScreen !== origin.startedSideChatOnScreen) return false;
  return true;
}

function claimAccountSwitch(queryClient: QueryClient, origin: AccountSwitchOrigin): boolean {
  let bySession = inFlightAccountSwitches.get(queryClient);
  if (!bySession) {
    bySession = new Map();
    inFlightAccountSwitches.set(queryClient, bySession);
  }
  let entries = bySession.get(origin.sessionId);
  if (!entries) {
    entries = new Set();
    bySession.set(origin.sessionId, entries);
  }
  for (const existing of entries) {
    if (sameSwitchConnection(existing.connection, origin.connection)) return false;
  }
  entries.add(origin);
  return true;
}

function releaseAccountSwitch(queryClient: QueryClient, origin: AccountSwitchOrigin): void {
  const bySession = inFlightAccountSwitches.get(queryClient);
  if (!bySession) return;
  const entries = bySession.get(origin.sessionId);
  if (!entries) return;
  entries.delete(origin);
  if (entries.size === 0) {
    bySession.delete(origin.sessionId);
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
  guard: AccountSwitchConnectionGuard = captureAccountSwitchConnectionGuard(),
) {
  try {
    const [latest] = await client.getSessions([id]);
    if (!isAccountSwitchConnectionCurrent(guard)) return null;
    if (!latest || latest.id !== id) throw new Error("세션을 다시 열어 주세요.");
    applySession(queryClient, latest);
    return latest;
  } catch (error) {
    if (isAccountSwitchConnectionCurrent(guard)) {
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
    if (isAccountSwitchConnectionCurrent(origin.connection)) {
      await confirmAccount(client, queryClient, sessionId, origin.connection);
    }
    throw error;
  }
  if (!isAccountSwitchConnectionCurrent(origin.connection)) {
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
  useConnectionGuardRevision();
  const scopeKey = connectionScopeKey(queryClient);
  const mutation = useMutation({
    scope: { id: `session-options-${sessionId}-${scopeKey}` },
    mutationKey: ["session-account", sessionId, scopeKey],
    networkMode: "always",
    retry: false,
    mutationFn: async ({ accountId, origin, meta }: AccountSwitchVars<M>) => {
      if (!isAccountSwitchConnectionCurrent(origin.connection)) {
        throw new Error("Connection scope changed before account switch");
      }
      beforeSwitch?.(meta);
      return switchAccount(client, queryClient, origin.sessionId, accountId, origin);
    },
    onSuccess: (updated, { accountId, origin, meta }) => {
      if (!isAccountSwitchConnectionCurrent(origin.connection)) return;
      if (updated.id !== origin.sessionId) {
        if (!isAccountSwitchOriginCurrent(origin)) {
          toast.success(t("limit.started"), {
            description: t("limit.startedKeptHint"),
            action: {
              label: t("limit.open"),
              onClick: () => {
                if (!isAccountSwitchConnectionCurrent(origin.connection)) return;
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
      if (!isAccountSwitchConnectionCurrent(origin.connection)) return;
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
  const pendingVars = mutation.variables as AccountSwitchVars<M> | undefined;
  return {
    isPending:
      mutation.isPending &&
      (!pendingVars || isAccountSwitchConnectionCurrent(pendingVars.origin.connection)),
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
      const guard = captureAccountSwitchConnectionGuard();
      const latest = await confirmAccount(client, queryClient, id, guard);
      if (!latest) {
        throw new DOMException(
          "Account confirmation cancelled due to connection change",
          "AbortError",
        );
      }
      return false;
    },
  });
}
