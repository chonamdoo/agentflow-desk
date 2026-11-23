import type { InboxItem, Snapshot } from "@codeden/contracts";
import { type QueryClient, queryOptions, replaceEqualDeep } from "@tanstack/react-query";
import type { CodeDenClient } from "./api/client";

export const snapshotKey = ["snapshot"] as const;

const wsInboxSeqByClient = new WeakMap<QueryClient, number>();
const snapshotEpochByClient = new WeakMap<QueryClient, number>();
const snapshotReads = new WeakMap<Snapshot, { epoch: number | undefined; wsInboxSeq: number }>();

function isAfItem(item: InboxItem): boolean {
  return item.id.startsWith("af:");
}

function replaceAfInbox(items: InboxItem[], afSource: InboxItem[]): InboxItem[] {
  return [...items.filter((item) => !isAfItem(item)), ...afSource.filter(isAfItem)];
}

function mergeInbox(items: InboxItem[], previous: InboxItem[]): InboxItem[] {
  const incomingIds = new Set(items.map((item) => item.id));
  const preservedResolved = previous.filter(
    (item) => item.status !== "open" && !isAfItem(item) && !incomingIds.has(item.id),
  );
  return [...items, ...preservedResolved];
}

export function getWsInboxSeq(queryClient: QueryClient): number {
  return wsInboxSeqByClient.get(queryClient) ?? 0;
}

export function advanceSnapshotEpoch(queryClient: QueryClient): void {
  snapshotEpochByClient.set(queryClient, (snapshotEpochByClient.get(queryClient) ?? 0) + 1);
}

export function applyLiveInbox(queryClient: QueryClient, items: InboxItem[]): void {
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
    if (!s) return s;
    wsInboxSeqByClient.set(queryClient, getWsInboxSeq(queryClient) + 1);
    return { ...s, inbox: replaceAfInbox(s.inbox, items) };
  });
}

export function mergeGuardedSnapshot(
  prev: Snapshot | undefined,
  snap: Snapshot,
  queryClient: QueryClient,
  seqBefore: number,
  resetSequence = false,
): Snapshot {
  if (!prev) return snap;
  const receivedLiveInbox = getWsInboxSeq(queryClient) !== seqBefore;
  if (!resetSequence && prev.seq > snap.seq) {
    return receivedLiveInbox ? prev : { ...prev, inbox: replaceAfInbox(prev.inbox, snap.inbox) };
  }
  const inbox = receivedLiveInbox ? replaceAfInbox(snap.inbox, prev.inbox) : snap.inbox;
  return { ...snap, inbox: mergeInbox(inbox, prev.inbox) };
}

export function snapshotQueryOptions(client: CodeDenClient, queryClient: QueryClient) {
  return queryOptions({
    queryKey: snapshotKey,
    queryFn: async () => {
      const epoch = snapshotEpochByClient.get(queryClient);
      const wsInboxSeq = getWsInboxSeq(queryClient);
      const snap = { ...(await client.getSnapshot()) };
      snapshotReads.set(snap, { epoch, wsInboxSeq });
      return snap;
    },
    structuralSharing: (oldData, newData) => {
      const prev = oldData as Snapshot | undefined;
      const snap = newData as Snapshot;
      const read = snapshotReads.get(snap);
      if (!read) return replaceEqualDeep(prev, snap);

      snapshotReads.delete(snap);
      if (prev && read.epoch !== snapshotEpochByClient.get(queryClient)) return prev;
      return replaceEqualDeep(prev, mergeGuardedSnapshot(prev, snap, queryClient, read.wsInboxSeq));
    },
  });
}
