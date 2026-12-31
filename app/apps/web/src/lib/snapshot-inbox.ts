import type { InboxItem, Snapshot, UiServerMessage } from "@codeden/contracts";
import { type QueryClient, queryOptions } from "@tanstack/react-query";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import type { CodeDenClient } from "./api/client";
import { isAfInboxItem } from "./inbox";
import {
  getPersonalAssistAuthorityState,
  isPersonalAssistEpochCurrent,
  withoutPersonalReplyStyleCapability,
} from "./personal-assist-authority";

import { clearSnapshotCoalesce, coalesceSnapshotRequest } from "./snapshot-coalesce";

export const snapshotKey = ["snapshot"] as const;

const wsInboxSeqByClient = new WeakMap<QueryClient, number>();
const snapshotEpochByClient = new WeakMap<QueryClient, number>();
const snapshotHostByClient = new WeakMap<QueryClient, string | null>();
const snapshotReceivedAtByClient = new WeakMap<QueryClient, string | null>();
const snapshotHostListenersByClient = new WeakMap<QueryClient, Set<() => void>>();
const retiredInboxServers = new WeakMap<QueryClient, Set<string>>();
const snapshotInvalidateWatchers = new WeakMap<QueryClient, Set<CodeDenClient>>();

export interface ConnectionResponseGuard {
  readonly hostInstanceId: string | null;
  readonly accountScope: string | null;
  readonly authEpoch: number;
}

export function captureConnectionResponseGuard(): ConnectionResponseGuard {
  const conn = useConnectionStore.getState();
  return {
    hostInstanceId: conn.hostInstanceId,
    accountScope: conn.accountScope,
    authEpoch: getComposerDraftAuthEpoch(),
  };
}

export function isConnectionResponseGuardCurrent(guard: ConnectionResponseGuard): boolean {
  const conn = useConnectionStore.getState();
  return (
    conn.auth !== "unauthorized" &&
    !conn.hostOriginExpired &&
    conn.hostInstanceId === guard.hostInstanceId &&
    conn.accountScope === guard.accountScope &&
    getComposerDraftAuthEpoch() === guard.authEpoch
  );
}

export function getSnapshotHost(queryClient: QueryClient): string | null | undefined {
  return snapshotHostByClient.get(queryClient);
}

export function getSnapshotReceivedAt(queryClient: QueryClient): string | null {
  return snapshotReceivedAtByClient.get(queryClient) ?? null;
}

export function subscribeSnapshotHost(queryClient: QueryClient, listener: () => void): () => void {
  let listeners = snapshotHostListenersByClient.get(queryClient);
  if (!listeners) {
    listeners = new Set();
    snapshotHostListenersByClient.set(queryClient, listeners);
  }
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function setSnapshotHost(
  queryClient: QueryClient,
  hostInstanceId: string | null,
  receivedAt?: string | null,
): void {
  const prevHost = snapshotHostByClient.get(queryClient);
  const nextReceivedAt = receivedAt ?? null;
  const prevReceivedAt = snapshotReceivedAtByClient.get(queryClient) ?? null;
  snapshotHostByClient.set(queryClient, hostInstanceId);
  snapshotReceivedAtByClient.set(queryClient, nextReceivedAt);
  if (prevHost !== hostInstanceId || prevReceivedAt !== nextReceivedAt) {
    for (const listener of snapshotHostListenersByClient.get(queryClient) ?? []) {
      listener();
    }
  }
}

function watchSnapshotInvalidations(client: CodeDenClient, queryClient: QueryClient): void {
  let clients = snapshotInvalidateWatchers.get(queryClient);
  if (clients) {
    clients.add(client);
    return;
  }
  clients = new Set([client]);
  snapshotInvalidateWatchers.set(queryClient, clients);
  queryClient.getQueryCache().subscribe((event) => {
    if (
      event.type === "updated" &&
      event.query.queryKey[0] === "snapshot" &&
      event.action.type === "invalidate"
    ) {
      for (const watched of snapshotInvalidateWatchers.get(queryClient) ?? []) {
        clearSnapshotCoalesce(watched);
      }
    }
  });
}

type LiveInbox = Extract<UiServerMessage, { type: "inbox" }>;
type AfInboxVersion = NonNullable<Snapshot["afInboxVersion"]>;

interface SnapshotReadGuard {
  epoch: number | undefined;
  wsInboxSeq: number;
  inboxServerId: string | undefined;
}

function replaceAfInbox(items: InboxItem[], afSource: InboxItem[]): InboxItem[] {
  return [...items.filter((item) => !isAfInboxItem(item)), ...afSource.filter(isAfInboxItem)];
}

function mergeInbox(items: InboxItem[], previous: InboxItem[]): InboxItem[] {
  const incomingIds = new Set(items.map((item) => item.id));
  const preservedResolved = previous.filter(
    (item) => item.status !== "open" && !isAfInboxItem(item) && !incomingIds.has(item.id),
  );
  return [...items, ...preservedResolved];
}

function getWsInboxSeq(queryClient: QueryClient): number {
  return wsInboxSeqByClient.get(queryClient) ?? 0;
}

export function snapshotReadGuard(queryClient: QueryClient): SnapshotReadGuard {
  return {
    epoch: snapshotEpochByClient.get(queryClient),
    wsInboxSeq: getWsInboxSeq(queryClient),
    inboxServerId: queryClient.getQueryData<Snapshot>(snapshotKey)?.afInboxVersion?.serverId,
  };
}

export function advanceSnapshotEpoch(queryClient: QueryClient): void {
  snapshotEpochByClient.set(queryClient, (snapshotEpochByClient.get(queryClient) ?? 0) + 1);
}

function isRetiredInboxServer(queryClient: QueryClient, version: AfInboxVersion): boolean {
  return retiredInboxServers.get(queryClient)?.has(version.serverId) ?? false;
}

function retirePreviousInboxServer(
  queryClient: QueryClient,
  current: AfInboxVersion | undefined,
  next: AfInboxVersion | undefined,
): void {
  if (!current || !next || current.serverId === next.serverId) return;
  const retired = retiredInboxServers.get(queryClient) ?? new Set<string>();
  retired.add(current.serverId);
  retiredInboxServers.set(queryClient, retired);
}

export function applyLiveInbox(
  queryClient: QueryClient,
  { items, afInboxVersion }: LiveInbox,
): void {
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
    if (!s) return s;
    const current = s.afInboxVersion;
    if (afInboxVersion) {
      if (isRetiredInboxServer(queryClient, afInboxVersion)) return s;
      if (
        current?.serverId === afInboxVersion.serverId &&
        current.revision >= afInboxVersion.revision
      ) {
        return s;
      }
    }
    retirePreviousInboxServer(queryClient, current, afInboxVersion);
    wsInboxSeqByClient.set(queryClient, getWsInboxSeq(queryClient) + 1);
    return { ...s, inbox: replaceAfInbox(s.inbox, items), afInboxVersion };
  });
}

function latestAfInbox(
  queryClient: QueryClient,
  prev: Snapshot,
  snap: Snapshot,
  read: SnapshotReadGuard,
  resetSequence: boolean,
  crossedRestart: boolean,
): Snapshot {
  const current = prev.afInboxVersion;
  const incoming = snap.afInboxVersion;
  if (current && !incoming) return prev;
  if (incoming && isRetiredInboxServer(queryClient, incoming)) return prev;
  if (current && incoming?.serverId === current.serverId) {
    return incoming.revision > current.revision ? snap : prev;
  }
  if (crossedRestart) return prev;
  if (!incoming || !current) return getWsInboxSeq(queryClient) !== read.wsInboxSeq ? prev : snap;
  return resetSequence || current.serverId === read.inboxServerId ? snap : prev;
}

export function mergeGuardedSnapshot(
  prev: Snapshot | undefined,
  snap: Snapshot,
  queryClient: QueryClient,
  read: SnapshotReadGuard,
  resetSequence = false,
): Snapshot {
  if (!prev) return snap;
  const crossedRestart = !resetSequence && read.epoch !== snapshotEpochByClient.get(queryClient);
  const afSource = latestAfInbox(queryClient, prev, snap, read, resetSequence, crossedRestart);
  const afInboxVersion = afSource.afInboxVersion;
  retirePreviousInboxServer(queryClient, prev.afInboxVersion, afInboxVersion);
  if (
    crossedRestart ||
    (!resetSequence &&
      (prev.seq > snap.seq || (prev.seq === snap.seq && prev.generatedAt > snap.generatedAt)))
  ) {
    return afSource === prev
      ? prev
      : { ...prev, inbox: replaceAfInbox(prev.inbox, snap.inbox), afInboxVersion };
  }
  const inbox = afSource === snap ? snap.inbox : replaceAfInbox(snap.inbox, prev.inbox);
  return { ...snap, inbox: resetSequence ? inbox : mergeInbox(inbox, prev.inbox), afInboxVersion };
}

export function snapshotQueryOptions(client: CodeDenClient, queryClient: QueryClient) {
  watchSnapshotInvalidations(client, queryClient);
  return queryOptions({
    queryKey: snapshotKey,
    queryFn: async ({ signal }) => {
      signal?.throwIfAborted();
      const onAbort = () => {
        clearSnapshotCoalesce(client);
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      try {
        const read = snapshotReadGuard(queryClient);
        const guard = captureConnectionResponseGuard();
        const authorityEpoch = getPersonalAssistAuthorityState().epoch;
        const snap = await coalesceSnapshotRequest(client, () => client.getSnapshot());
        if (!isConnectionResponseGuardCurrent(guard)) {
          throw new Error("Connection scope changed while loading snapshot");
        }
        const guarded = isPersonalAssistEpochCurrent(authorityEpoch)
          ? snap
          : withoutPersonalReplyStyleCapability(snap);
        const prev = queryClient.getQueryData<Snapshot>(snapshotKey);
        const merged = mergeGuardedSnapshot(prev, guarded, queryClient, read);
        setSnapshotHost(queryClient, guard.hostInstanceId, new Date().toISOString());
        return merged;
      } finally {
        signal?.removeEventListener("abort", onAbort);
      }
    },
  });
}
