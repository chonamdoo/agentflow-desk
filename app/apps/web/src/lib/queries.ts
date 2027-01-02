import {
  type AgentEvent,
  isAgentEnvelope,
  type Project,
  type ProjectCheck,
  type ProviderInfo,
  type Session,
  type SessionSnapshot,
  type Snapshot,
} from "@codeden/contracts";
import {
  QueryClient,
  QueryClientContext,
  skipToken,
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { t as translate } from "@/lib/i18n";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { type CodeDenClient, useClient, useOptionalClient } from "./api";
import { onLiveEvent } from "./realtime";
import { sessionLoader } from "./session-batch";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
  snapshotKey,
  snapshotQueryOptions,
} from "./snapshot-inbox";
import {
  hasEarlierTurns,
  type TranscriptState,
  transcriptFromSnapshot,
} from "./transcript/reducer";

export { snapshotKey };

export function useCachedProviders() {
  const client = useClient();
  const queryClient = useQueryClient();
  return useQuery({
    ...snapshotQueryOptions(client, queryClient),
    enabled: false,
    select: (s: Snapshot) => s.providers,
  }).data;
}

/** The app snapshot (projects, sessions, inbox, automations, settings), kept live by realtime. */
export function useSnapshot() {
  const client = useClient();
  const queryClient = useQueryClient();
  return useQuery({
    ...snapshotQueryOptions(client, queryClient),
    staleTime: Infinity,
  });
}

/**
 * Select from the snapshot with a stable fallback. The fallback stands in until the snapshot
 * loads, so a view that would say "nothing here" or "none" from an empty fallback reads
 * `useSnapshot().data` instead and shows a loading state while it is undefined (#400).
 */
const EMPTY_PROVIDERS: ProviderInfo[] = [];
const EMPTY_DISABLED: string[] = [];

const fallbackSnapshotQueryClient = new QueryClient({
  defaultOptions: { queries: { retry: false } },
});

type SelectedSnapshotValue<T> = { readonly value: T };

export function useSnapshotData<T>(select: (s: Snapshot) => T, fallback: T): T {
  const client = useClient();
  const queryClient = useQueryClient();
  const selectValue = useCallback(
    (snapshot: Snapshot): SelectedSnapshotValue<T> => ({ value: select(snapshot) }),
    [select],
  );
  const { data } = useQuery({
    ...snapshotQueryOptions(client, queryClient),
    staleTime: Infinity,
    select: selectValue,
  });
  return data === undefined ? fallback : data.value;
}

const DISABLED_OPTIONAL_SNAPSHOT_KEY = ["__optional_snapshot_disabled__"] as const;

export function useOptionalSnapshotData<T>(select: (s: Snapshot) => T, fallback: T): T {
  const queryClient = useContext(QueryClientContext);
  const client = useOptionalClient();
  const activeClient = queryClient ?? fallbackSnapshotQueryClient;
  const liveOptions = client ? snapshotQueryOptions(client, activeClient) : null;
  const selectValue = useCallback(
    (snapshot: Snapshot): SelectedSnapshotValue<T> => ({ value: select(snapshot) }),
    [select],
  );
  const { data } = useQuery<Snapshot, Error, SelectedSnapshotValue<T>>(
    {
      queryKey: liveOptions ? liveOptions.queryKey : DISABLED_OPTIONAL_SNAPSHOT_KEY,
      queryFn: liveOptions
        ? (ctx) => {
            if (typeof liveOptions.queryFn !== "function") {
              throw new Error("snapshot queryFn unavailable");
            }
            return liveOptions.queryFn(ctx as never);
          }
        : skipToken,
      enabled: Boolean(queryClient && liveOptions),
      staleTime: Infinity,
      select: selectValue,
    },
    activeClient,
  );
  return data === undefined ? fallback : data.value;
}

export function useEnabledProviders(keepId?: string): ProviderInfo[] {
  const providers = useSnapshotData((s) => s.runner.providers, EMPTY_PROVIDERS);
  const disabled = useSnapshotData((s) => s.settings.providers.disabled, EMPTY_DISABLED);
  return useMemo(() => {
    if (disabled.length === 0) return providers;
    const off = new Set(disabled);
    return providers.filter((p) => p.id === keepId || !off.has(p.id));
  }, [providers, disabled, keepId]);
}

export const setupKey = ["setup"] as const;

/**
 * Setup detection (installed? signed in?) for agent providers and tools (§14). The server
 * caches detection, so reading it is cheap; `staleTime` limits refetching from places that only
 * need a recent answer, such as the model picker.
 */
export function useSetupStatus(opts: { staleTime?: number } = {}) {
  const client = useClient();
  return useQuery({
    queryKey: setupKey,
    queryFn: () => client.getSetupStatus(),
    ...(opts.staleTime !== undefined ? { staleTime: opts.staleTime } : {}),
  });
}

/** Run setup detection again now, past the server's cache, and share the answer. */
export function useRecheckSetup() {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => client.getSetupStatus({ refresh: true }),
    onSuccess: (next) => queryClient.setQueryData(setupKey, next),
  });
}

/**
 * The query holding a session the snapshot doesn't carry, fetched by id: the session, or null
 * when the server has none by that id.
 */
export const sessionRecordKey = (sessionId: string) => ["session-record", sessionId] as const;

/**
 * The query of one session fetched by id. Fetched once and kept (realtime keeps it current),
 * through the client's loader, so the lookups a render starts share one request.
 */
function sessionRecordQuery(client: CodeDenClient, sessionId: string, enabled: boolean) {
  return {
    queryKey: sessionRecordKey(sessionId),
    queryFn: () => sessionLoader(client)(sessionId),
    enabled,
    staleTime: Infinity,
    retry: false,
  };
}

type ListedSession = { readonly ready: boolean; readonly listed: Session | undefined };
const SNAPSHOT_NOT_READY: ListedSession = { ready: false, listed: undefined };

/**
 * A session by id, from the snapshot, or fetched when the snapshot doesn't carry it: one
 * archived before its recent window, opened from a link, a search hit or a factory item (§6).
 * Realtime keeps the fetched copy current (`syncSessionQueries`). `loading` while fetching.
 */
export function useSessionLookup(sessionId: string | undefined): {
  session: Session | undefined;
  loading: boolean;
  lookupFailed: boolean;
} {
  const client = useClient();
  const { ready, listed } = useSnapshotData<ListedSession>(
    (s) => ({ ready: true, listed: s.sessions.find((x) => x.id === sessionId) }),
    SNAPSHOT_NOT_READY,
  );
  const fetch = Boolean(sessionId && ready && !listed);
  const record = useQuery(sessionRecordQuery(client, sessionId ?? "", fetch));
  return {
    session: listed ?? (fetch ? (record.data ?? undefined) : undefined),
    loading: Boolean(sessionId) && (!ready || (fetch && record.isLoading)),
    lookupFailed: fetch && record.isError,
  };
}

/** The sessions the lookups found (a combine for `useQueries`, so it stays stable). */
function foundSessions(results: { data?: Session | null }[]): Session[] {
  return results.flatMap((r) => (r.data ? [r.data] : []));
}

/**
 * Several sessions by id, found as `useSessionLookup` finds one: from the snapshot, else
 * fetched, all of them in one request, and kept current the same way. Ids that don't exist
 * are left out. The map stays the same while what it holds doesn't change.
 */
export function useSessionLookups(sessionIds: readonly string[]): ReadonlyMap<string, Session> {
  const client = useClient();
  const { data: snapshot } = useSnapshot();
  // The ids as one value, so a new array with the same ids changes nothing.
  const key = [...new Set(sessionIds)].sort().join("\n");
  const missing = useMemo(() => {
    if (!snapshot || !key) return [];
    const listed = new Set(snapshot.sessions.map((s) => s.id));
    return key.split("\n").filter((id) => !listed.has(id));
  }, [snapshot, key]);
  const fetched = useQueries({
    queries: missing.map((id) => sessionRecordQuery(client, id, true)),
    combine: foundSessions,
  });
  return useMemo(() => {
    const found = new Map<string, Session>();
    if (!snapshot || !key) return found;
    const wanted = new Set(key.split("\n"));
    for (const s of snapshot.sessions) if (wanted.has(s.id)) found.set(s.id, s);
    for (const s of fetched) found.set(s.id, s);
    return found;
  }, [snapshot, key, fetched]);
}

export function useSession(sessionId: string | undefined): Session | undefined {
  return useSessionLookup(sessionId).session;
}

export function useProject(projectId: string | null | undefined): Project | undefined {
  return useSnapshotData(
    (s) =>
      s.projects.find((x) => x.id === projectId) ??
      s.projects.find((x) => {
        const afProj = s.af?.projects?.find((af) => af.id === projectId);
        return Boolean(afProj && x.path === afProj.path);
      }),
    undefined,
  );
}

/**
 * Whether a session's project is archived, which makes its sessions read-only. The snapshot
 * lists active projects only and a project is archived, never deleted, so a project id it no
 * longer holds is an archived one. False without a project and while the snapshot loads.
 */
export function useProjectArchived(projectId: string | null | undefined): boolean {
  return useSnapshotData(
    (s) => Boolean(projectId) && !s.projects.some((x) => x.id === projectId),
    false,
  );
}

const NO_CHECKS: ProjectCheck[] = [];

/**
 * The project's checks a new session would freeze (§9 Project checks), read from its
 * `.codeden/project.json`; empty while loading and when it has none. Read again when the
 * New session view opens, so an edit to the file shows up.
 */
export function useProjectChecks(projectId: string): ProjectCheck[] {
  const client = useClient();
  const { data } = useQuery({
    queryKey: ["project-checks", projectId] as const,
    queryFn: () => client.listProjectChecks(projectId),
    staleTime: 30_000,
    // A server restart mid-request must not hide the option until the view opens again.
    retry: 3,
  });
  return data ?? NO_CHECKS;
}

/** Root turns a transcript opens with, and each page of earlier ones adds. */
export const TRANSCRIPT_PAGE_TURNS = 20;

function transcriptQuery(
  client: CodeDenClient,
  sessionId: string | undefined,
  turns: number,
  item: string | undefined,
  hostInstanceId: string | null,
  accountScope: string | null,
) {
  return {
    queryKey: [
      "session",
      sessionId,
      turns,
      item ?? null,
      hostInstanceId ?? null,
      accountScope ?? null,
    ] as const,
    queryFn: async ({ signal }: { signal: AbortSignal }) => {
      const guard = {
        hostInstanceId,
        accountScope,
        authEpoch: getComposerDraftAuthEpoch(),
      };
      const snap = await client.getSessionSnapshot(
        sessionId ?? "",
        {
          turns,
          countEarlier: false,
          ...(item ? { item } : {}),
        },
        { signal },
      );
      if (!isConnectionResponseGuardCurrent(guard)) {
        throw new Error("Connection scope changed while loading session snapshot");
      }
      return snap;
    },
    enabled: Boolean(sessionId),
    staleTime: Infinity,
  };
}

function focusedPage(snapshot: SessionSnapshot | undefined): TranscriptState | undefined {
  if (!snapshot?.focused) return undefined;
  return transcriptFromSnapshot({
    ...snapshot,
    ...snapshot.focused,
    earlierTurns: 0,
    hasMoreTurns: false,
  });
}

function touchesFocusedEvent(
  page: NonNullable<SessionSnapshot["focused"]>,
  event: AgentEvent,
): boolean {
  const turns = new Set(page.turns.map((turn) => turn.id));
  const children = new Set(page.threads.filter((t) => t.parentThreadId).map((thread) => thread.id));
  const items = new Set(page.items.map((entry) => entry.item.id));
  const cardThreads = new Set(
    page.items.flatMap((entry) =>
      entry.item.kind === "subagent" ? [entry.item.childThreadId] : [],
    ),
  );
  switch (event.type) {
    case "thread.started":
      return (
        children.has(event.thread.id) ||
        cardThreads.has(event.thread.id) ||
        Boolean(event.thread.parentItemId && items.has(event.thread.parentItemId))
      );
    case "turn.started":
    case "turn.completed":
    case "turn.failed":
    case "turn.interrupted":
    case "item.started":
    case "item.updated":
    case "item.completed":
      return turns.has(event.turnId) || children.has(event.threadId);
    default:
      return false;
  }
}

export function useFocusedTranscript(sessionId: string, item: string | undefined) {
  const client = useClient();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  return useQuery({
    ...transcriptQuery(
      client,
      sessionId,
      TRANSCRIPT_PAGE_TURNS,
      item,
      hostInstanceId,
      accountScope,
    ),
    enabled: Boolean(item),
    select: focusedPage,
  }).data;
}

/**
 * Load a session's transcript into the live store and return it. Only its latest root turns are
 * fetched (`turns`, a page by default), reaching back to `item` when given (a search hit), so a
 * long-lived session never downloads its whole history; `useEarlierTurns` adds earlier pages.
 * Every caller shares the session's one transcript in the store.
 */
export function useTranscript(
  sessionId: string | undefined,
  opts: { turns?: number; item?: string } = {},
): {
  transcript: TranscriptState | undefined;
  focusedTranscript: TranscriptState | undefined;
  isLoading: boolean;
  error: Error | null;
} {
  const client = useClient();
  const queryClient = useQueryClient();
  const turns = opts.turns ?? TRANSCRIPT_PAGE_TURNS;
  const item = opts.item;
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const authEpoch = useComposerDraftAuthEpoch();
  const query = useQuery(
    transcriptQuery(client, sessionId, turns, item, hostInstanceId, accountScope),
  );
  useEffect(() => {
    if (!query.data || query.dataUpdatedAt === 0) return;
    if (!isConnectionResponseGuardCurrent({ hostInstanceId, accountScope, authEpoch })) return;
    useTranscriptsStore.getState().load(query.data, { replace: false, hostInstanceId });
  }, [query.data, query.dataUpdatedAt, hostInstanceId, accountScope, authEpoch]);
  const seq = query.data?.seq;
  useEffect(() => {
    if (!sessionId || seq === undefined || !item) return;
    const { queryKey } = transcriptQuery(
      client,
      sessionId,
      turns,
      item,
      hostInstanceId,
      accountScope,
    );
    return onLiveEvent((env) => {
      if (!isAgentEnvelope(env) || env.sessionId !== sessionId) return;
      const snapshot = queryClient.getQueryData<SessionSnapshot>(queryKey);
      if (
        snapshot?.focused &&
        env.seq > snapshot.seq &&
        touchesFocusedEvent(snapshot.focused, env.payload)
      ) {
        void queryClient.invalidateQueries({ queryKey, exact: true }, { cancelRefetch: false });
      }
    });
  }, [accountScope, client, hostInstanceId, item, queryClient, sessionId, seq, turns]);
  const transcript = useTranscriptsStore((s) => (sessionId ? s.byId[sessionId] : undefined));
  const focusedTranscript = useMemo(() => focusedPage(query.data), [query.data]);
  return { transcript, focusedTranscript, isLoading: query.isLoading, error: query.error };
}

export type EarlierTurnsStatus = "idle" | "loading" | "success" | "end" | "error";

export interface EarlierTurns {
  count: number;
  hasMore: boolean;
  loading: boolean;
  status: EarlierTurnsStatus;
  error: string | null;
  load: () => void;
}

export function useEarlierTurns(sessionId: string): EarlierTurns {
  const client = useClient();
  const inFlightSessionsRef = useRef<Set<string>>(new Set());
  const [phase, setPhase] = useState<{
    readonly sessionId: string;
    readonly loadedOnce: boolean;
    readonly error: string | null;
  }>({ sessionId, loadedOnce: false, error: null });

  const scopedPhase =
    phase.sessionId === sessionId ? phase : { sessionId, loadedOnce: false, error: null };

  const count = useTranscriptsStore((s) => s.byId[sessionId]?.earlierTurns ?? 0);
  const hasMore = useTranscriptsStore((s) => {
    const transcript = s.byId[sessionId];
    return transcript ? hasEarlierTurns(transcript) : false;
  });
  const page = useMutation({
    mutationFn: async (targetSessionId: string) => {
      const guard = captureConnectionResponseGuard();
      const t = useTranscriptsStore.getState().byId[targetSessionId];
      const before = t?.rootThreadId ? t.threads[t.rootThreadId]?.turnIds[0] : undefined;
      if (!t || !before || !hasEarlierTurns(t)) return;
      const snap = await client.getSessionSnapshot(targetSessionId, {
        turns: TRANSCRIPT_PAGE_TURNS,
        before,
        countEarlier: false,
      });
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        !useTranscriptsStore.getState().byId[targetSessionId]
      ) {
        return;
      }
      useTranscriptsStore.getState().load(snap, { hostInstanceId: guard.hostInstanceId });
    },
    onSuccess: (_data, targetSessionId) => {
      inFlightSessionsRef.current.delete(targetSessionId);
      setPhase((prev) =>
        prev.sessionId === targetSessionId
          ? { sessionId: targetSessionId, loadedOnce: true, error: null }
          : prev,
      );
    },
    onError: (error, targetSessionId) => {
      inFlightSessionsRef.current.delete(targetSessionId);
      const message = error instanceof Error ? error.message : String(error);
      const fallbackMsg = translate("transcript.earlierError");
      setPhase((prev) =>
        prev.sessionId === targetSessionId
          ? {
              sessionId: targetSessionId,
              loadedOnce: prev.loadedOnce,
              error: message || fallbackMsg,
            }
          : prev,
      );
      toast.error(fallbackMsg, { description: message });
    },
  });

  const loading = page.isPending && page.variables === sessionId;
  const status: EarlierTurnsStatus = loading
    ? "loading"
    : scopedPhase.error
      ? "error"
      : !hasMore
        ? "end"
        : scopedPhase.loadedOnce
          ? "success"
          : "idle";

  return {
    count,
    hasMore,
    loading,
    status,
    error: scopedPhase.error,
    load: () => {
      if (inFlightSessionsRef.current.has(sessionId) || loading || !hasMore) return;
      inFlightSessionsRef.current.add(sessionId);
      setPhase((prev) => ({
        sessionId,
        loadedOnce: prev.sessionId === sessionId ? prev.loadedOnce : false,
        error: null,
      }));
      page.mutate(sessionId);
    },
  };
}
