import type { InboxItem, Snapshot } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import type { CodeDenClient } from "./api/client";

export const snapshotKey = ["snapshot"] as const;

const wsInboxSeqByClient = new WeakMap<QueryClient, number>();

function isAfItem(item: InboxItem): boolean {
  return item.id.startsWith("af:");
}

function replaceAfInbox(items: InboxItem[], liveItems: InboxItem[]): InboxItem[] {
  return [...items.filter((item) => !isAfItem(item)), ...liveItems.filter(isAfItem)];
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
  if (!resetSequence && prev.seq > snap.seq) return prev;
  const receivedLiveInbox = getWsInboxSeq(queryClient) !== seqBefore;
  const inbox = receivedLiveInbox ? replaceAfInbox(snap.inbox, prev.inbox) : snap.inbox;
  return { ...snap, inbox: mergeInbox(inbox, prev.inbox) };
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
