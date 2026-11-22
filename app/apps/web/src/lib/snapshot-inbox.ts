import type { InboxItem, Snapshot } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import type { CodeDenClient } from "./api/client";

export const snapshotKey = ["snapshot"] as const;

const wsInboxSeqByClient = new WeakMap<QueryClient, number>();

export function mergeInbox(items: InboxItem[], previous: InboxItem[]): InboxItem[] {
  const incomingIds = new Set(items.map((item) => item.id));
  const preservedResolved = previous.filter(
    (item) => item.status !== "open" && !item.id.startsWith("af:") && !incomingIds.has(item.id),
  );
  return [...items, ...preservedResolved];
}

export function getWsInboxSeq(queryClient: QueryClient): number {
  return wsInboxSeqByClient.get(queryClient) ?? 0;
}

export function applyLiveInbox(queryClient: QueryClient, items: InboxItem[]): void {
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
    if (!s) return s;
    wsInboxSeqByClient.set(queryClient, getWsInboxSeq(queryClient) + 1);
    return { ...s, inbox: mergeInbox(items, s.inbox) };
  });
}

export function mergeGuardedSnapshot(
  prev: Snapshot | undefined,
  snap: Snapshot,
  queryClient: QueryClient,
  seqBefore: number,
): Snapshot {
  if (!prev) return snap;
  const receivedLiveInbox = getWsInboxSeq(queryClient) !== seqBefore;
  const inbox = receivedLiveInbox
    ? mergeInbox(prev.inbox, snap.inbox)
    : mergeInbox(snap.inbox, prev.inbox);
  return { ...snap, inbox };
}

export async function fetchGuardedSnapshot(
  client: CodeDenClient,
  queryClient: QueryClient,
): Promise<Snapshot> {
  const seqBefore = getWsInboxSeq(queryClient);
  const snap = await client.getSnapshot();
  return mergeGuardedSnapshot(
    queryClient.getQueryData<Snapshot>(snapshotKey),
    snap,
    queryClient,
    seqBefore,
  );
}
