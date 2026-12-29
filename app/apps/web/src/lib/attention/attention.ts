import {
  type EventEnvelope,
  type InboxItem,
  type SessionToolApprovalRecord,
  SessionToolApprovalRequestedPayload,
  SessionToolApprovalResolvedPayload,
  type Snapshot,
} from "@codeden/contracts";
import { sessionToolApprovalToInboxItem } from "@/lib/tool-approvals";
import { isOpenBlocking, mergeAttentionInboxItems, toolApprovalInboxId } from "./blocking";
import { CHIME_DEBOUNCE_MS, createChimeDebouncer } from "./chime";
import type { TitleState } from "./title";

/** What the attention logic does to the outside world; the app passes the real ones. */
export interface AttentionEffects {
  chime(): void;
  showToast(item: InboxItem, opts: { offerNotifications: boolean }): void;
  dismissToast(itemId: string): void;
  setFavicon(active: boolean): void;
  setTitle(state: TitleState): void;
  canOfferNotifications(): boolean;
  setBadge?(count: number): void;
  notify?(item: InboxItem): void;
}

export interface AttentionSyncOptions {
  pendingToolApprovals?: readonly SessionToolApprovalRecord[];
  pendingToolApprovalsLoaded?: boolean;
  pendingToolApprovalsUpdatedAt?: number;
  pendingToolApprovalsFetchSeq?: number;
}

export interface VisibleQuestionTarget {
  sessionId: string;
  requestId: string;
}

export interface Attention {
  /** The snapshot or the tab's focus changed: update the favicon, title and sticky toasts. */
  sync(snapshot: Snapshot, focused: boolean, opts?: AttentionSyncOptions): void;
  /** A live event arrived. `snapshot` is the cache after the event was applied. */
  onEvent(env: EventEnvelope, snapshot: Snapshot): void;
  setVisibleQuestion(target: VisibleQuestionTarget | null): void;
  beginPendingFetch(): number;
  reconcilePending(): void;
  reset(): void;
}

export interface AttentionOptions {
  debounceMs?: number;
  now?: () => number;
}

/**
 * Getting the user's attention when an agent is blocked on them (an approval or a question):
 * a debounced chime and a sticky toast when one arrives live, and a favicon badge and a
 * flashing background title while any is open. Items already open when the page loaded never
 * chime or toast; their favicon and title cues still show.
 */
export function createAttention(effects: AttentionEffects, opts: AttentionOptions = {}): Attention {
  /** Inbox ids the page already knows about; seeded from the first snapshot. */
  let known: Set<string> | null = null;
  let pendingSeeded = false;
  let lastFocused = true;
  let visibleQuestion: VisibleQuestionTarget | null = null;
  let lastCacheUpdatedAt = 0;
  let reconnectCacheFloor: number | null = null;
  let fetchSeq = 0;
  let lastCacheFetchSeq = 0;
  let reconnectFetchFloor: number | null = null;
  /** Items with a sticky toast, and the event seq that raised it. */
  const toasts = new Map<string, number>();
  const toastMeta = new Map<
    string,
    { sessionId: string | null; requestId: string | null; kind: InboxItem["kind"] }
  >();
  const liveApprovals = new Map<
    string,
    {
      item: InboxItem;
      seenInCache: boolean;
      staleOnNextFreshCache: boolean;
      requestedAtFetchSeq: number;
    }
  >();
  const cacheApprovals = new Map<string, InboxItem>();
  const resolvedApprovals = new Set<string>();
  /** The toast currently carrying the desktop notification offer. */
  let offerItemId: string | null = null;
  const requestChime = createChimeDebouncer(
    () => effects.chime(),
    opts.debounceMs ?? CHIME_DEBOUNCE_MS,
    opts.now,
  );

  const seed = (items: InboxItem[], except?: string): Set<string> => {
    known = new Set(items.filter((i) => i.id !== except).map((i) => i.id));
    return known;
  };

  const dismiss = (itemId: string) => {
    toasts.delete(itemId);
    toastMeta.delete(itemId);
    if (offerItemId === itemId) offerItemId = null;
    effects.dismissToast(itemId);
  };

  const isSuppressedQuestionToast = (
    item: Pick<InboxItem, "kind" | "sessionId" | "requestId">,
  ): boolean =>
    item.kind === "question" &&
    visibleQuestion !== null &&
    item.sessionId === visibleQuestion.sessionId &&
    Boolean(item.requestId) &&
    item.requestId === visibleQuestion.requestId;

  const projectIdFor = (snapshot: Snapshot, sessionId: string): string | null =>
    snapshot.sessions.find((s) => s.id === sessionId)?.projectId ?? null;

  const toPendingInboxItem = (rec: SessionToolApprovalRecord, snapshot: Snapshot): InboxItem =>
    sessionToolApprovalToInboxItem(rec, rec.projectId ?? projectIdFor(snapshot, rec.sessionId));

  const notifyApproval = (item: InboxItem, snapshot: Snapshot, raisedAt: number) => {
    if (!isOpenBlocking(item)) return;
    const notifications = snapshot.settings.notifications;
    if (notifications.sound) requestChime();
    if (notifications.browser && !lastFocused) {
      effects.notify?.(item);
    }
    if (notifications.toasts) {
      const offerNotifications = offerItemId === null && effects.canOfferNotifications();
      if (offerNotifications) offerItemId = item.id;
      toasts.set(item.id, raisedAt);
      toastMeta.set(item.id, {
        sessionId: item.sessionId ?? null,
        requestId: item.requestId ?? null,
        kind: item.kind,
      });
      effects.showToast(item, { offerNotifications });
    }
  };

  const effectiveItems = (snapshot: Snapshot): InboxItem[] => {
    if (cacheApprovals.size === 0 && liveApprovals.size === 0) {
      return snapshot.inbox;
    }
    const approvalItems: InboxItem[] = [];
    for (const item of cacheApprovals.values()) {
      approvalItems.push(item);
    }
    for (const entry of liveApprovals.values()) {
      if (!cacheApprovals.has(entry.item.id)) {
        approvalItems.push(entry.item);
      }
    }
    return mergeAttentionInboxItems(snapshot.inbox, approvalItems);
  };

  const updateCues = (snapshot: Snapshot, focused: boolean) => {
    const items = effectiveItems(snapshot);
    const blocking = items.filter(isOpenBlocking).length;
    const open = items.filter((i) => i.status === "open").length;
    effects.setFavicon(blocking > 0);
    effects.setBadge?.(open);
    effects.setTitle({ count: open, flashing: blocking > 0 && !focused });
    for (const [itemId, raisedAt] of toasts) {
      const item = items.find((i) => i.id === itemId);
      const meta = toastMeta.get(itemId);
      const suppressed = item
        ? isSuppressedQuestionToast(item)
        : meta !== undefined &&
          isSuppressedQuestionToast({
            kind: meta.kind,
            sessionId: meta.sessionId,
            requestId: meta.requestId,
          });
      if (
        suppressed ||
        (item ? item.status !== "open" : snapshot.seq >= raisedAt && !liveApprovals.has(itemId))
      ) {
        dismiss(itemId);
      }
    }
  };

  return {
    sync(snapshot, focused, syncOpts) {
      lastFocused = focused;
      if (!known) seed(snapshot.inbox);
      if (syncOpts?.pendingToolApprovals !== undefined) {
        const loaded = syncOpts.pendingToolApprovalsLoaded ?? true;
        const updatedAt = syncOpts.pendingToolApprovalsUpdatedAt;
        const cacheFetchSeq = syncOpts.pendingToolApprovalsFetchSeq;
        const isStaleByFetch =
          cacheFetchSeq !== undefined &&
          (cacheFetchSeq < lastCacheFetchSeq ||
            (reconnectFetchFloor !== null && cacheFetchSeq <= reconnectFetchFloor));
        const isStaleByTime =
          updatedAt !== undefined &&
          (updatedAt < lastCacheUpdatedAt ||
            (cacheFetchSeq === undefined &&
              reconnectCacheFloor !== null &&
              updatedAt <= reconnectCacheFloor));
        if (loaded && !isStaleByFetch && !isStaleByTime) {
          if (updatedAt !== undefined) {
            lastCacheUpdatedAt = updatedAt;
          }
          if (cacheFetchSeq !== undefined) {
            lastCacheFetchSeq = cacheFetchSeq;
          }
          const prevCacheIds = new Set(cacheApprovals.keys());
          const nextPendingIds = new Set<string>();
          cacheApprovals.clear();
          for (const rec of syncOpts.pendingToolApprovals) {
            if (rec.status !== "pending") continue;
            const itemId = toolApprovalInboxId(rec.approvalId);
            if (resolvedApprovals.has(itemId)) continue;
            const item = toPendingInboxItem(rec, snapshot);
            nextPendingIds.add(itemId);
            cacheApprovals.set(itemId, item);
            if (!pendingSeeded) {
              known?.add(itemId);
            } else if (!known?.has(itemId)) {
              known?.add(itemId);
              notifyApproval(item, snapshot, snapshot.seq);
            }
          }
          if (!pendingSeeded) {
            pendingSeeded = true;
          }
          for (const itemId of prevCacheIds) {
            if (!nextPendingIds.has(itemId) && !liveApprovals.has(itemId) && toasts.has(itemId)) {
              dismiss(itemId);
            }
          }
          for (const [itemId, entry] of liveApprovals) {
            if (nextPendingIds.has(itemId)) {
              entry.seenInCache = true;
              entry.staleOnNextFreshCache = false;
            } else if (
              entry.seenInCache ||
              entry.staleOnNextFreshCache ||
              (cacheFetchSeq !== undefined && cacheFetchSeq > entry.requestedAtFetchSeq)
            ) {
              liveApprovals.delete(itemId);
              if (toasts.has(itemId)) dismiss(itemId);
            }
          }
          reconnectCacheFloor = null;
          reconnectFetchFloor = null;
        }
      }
      updateCues(snapshot, focused);
    },

    onEvent(env, snapshot) {
      if (env.type === "inbox.created") {
        const item = env.payload.item;
        const seen = known ?? seed(snapshot.inbox, item.id);
        if (seen.has(item.id)) return;
        seen.add(item.id);
        if (!isOpenBlocking(item)) return;
        const notifications = snapshot.settings.notifications;
        if (notifications.sound) requestChime();
        if (!notifications.toasts) return;
        if (isSuppressedQuestionToast(item)) return;
        const offerNotifications = offerItemId === null && effects.canOfferNotifications();
        if (offerNotifications) offerItemId = item.id;
        toasts.set(item.id, env.seq);
        toastMeta.set(item.id, {
          sessionId: item.sessionId ?? null,
          requestId: item.requestId ?? null,
          kind: item.kind,
        });
        effects.showToast(item, { offerNotifications });
        return;
      }

      if (env.type === "session.tool_approval.requested") {
        const parsed = SessionToolApprovalRequestedPayload.safeParse(env.payload);
        if (!parsed.success || parsed.data.status !== "pending") return;
        const rec: SessionToolApprovalRecord = {
          ...parsed.data,
          toolInput: parsed.data.toolInput ?? null,
        };
        const item = toPendingInboxItem(rec, snapshot);
        if (resolvedApprovals.has(item.id)) return;
        const seen = known ?? seed(snapshot.inbox, item.id);
        if (seen.has(item.id)) return;
        seen.add(item.id);
        liveApprovals.set(item.id, {
          item,
          seenInCache: cacheApprovals.has(item.id),
          staleOnNextFreshCache: false,
          requestedAtFetchSeq: fetchSeq,
        });
        notifyApproval(item, snapshot, env.seq);
        updateCues(snapshot, lastFocused);
        return;
      }

      if (env.type === "session.tool_approval.resolved") {
        const parsed = SessionToolApprovalResolvedPayload.safeParse(env.payload);
        if (!parsed.success || parsed.data.status === "pending") return;
        const itemId = toolApprovalInboxId(parsed.data.approvalId);
        resolvedApprovals.add(itemId);
        known?.add(itemId);
        liveApprovals.delete(itemId);
        cacheApprovals.delete(itemId);
        if (toasts.has(itemId)) dismiss(itemId);
        updateCues(snapshot, lastFocused);
      }
    },

    setVisibleQuestion(target) {
      visibleQuestion = target;
      if (!target) return;
      for (const [itemId, meta] of [...toastMeta.entries()]) {
        if (
          meta.kind === "question" &&
          meta.sessionId === target.sessionId &&
          meta.requestId === target.requestId
        ) {
          dismiss(itemId);
        }
      }
    },

    beginPendingFetch() {
      fetchSeq += 1;
      return fetchSeq;
    },

    reconcilePending() {
      reconnectCacheFloor = lastCacheUpdatedAt;
      reconnectFetchFloor = fetchSeq;
      for (const entry of liveApprovals.values()) {
        entry.staleOnNextFreshCache = true;
      }
    },

    reset() {
      for (const itemId of [...toasts.keys()]) {
        dismiss(itemId);
      }
      known = null;
      pendingSeeded = false;
      lastCacheUpdatedAt = 0;
      reconnectCacheFloor = null;
      fetchSeq += 1;
      lastCacheFetchSeq = fetchSeq;
      reconnectFetchFloor = null;
      liveApprovals.clear();
      cacheApprovals.clear();
      resolvedApprovals.clear();
      toastMeta.clear();
      visibleQuestion = null;
      offerItemId = null;
      effects.setFavicon(false);
      effects.setBadge?.(0);
      effects.setTitle({ count: 0, flashing: false });
    },
  };
}
