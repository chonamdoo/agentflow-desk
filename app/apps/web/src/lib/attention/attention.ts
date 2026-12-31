import {
  type EventEnvelope,
  type InboxItem,
  type SessionToolApprovalRecord,
  SessionToolApprovalRequestedPayload,
  SessionToolApprovalResolvedPayload,
  type Snapshot,
} from "@codeden/contracts";
import { sessionToolApprovalToInboxItem } from "@/lib/tool-approvals";
import {
  attentionEventKey,
  isOpenBlocking,
  mergeAttentionInboxItems,
  toolApprovalInboxId,
} from "./blocking";
import { CHIME_DEBOUNCE_MS, createChimeDebouncer } from "./chime";
import { deliverNotificationChannel } from "./delivery";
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
  notify?(item: InboxItem): boolean;
  isFocused?(): boolean;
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
  const resolvedKeys = new Set<string>();
  const chimedKeys = new Set<string>();
  /** The toast currently carrying the desktop notification offer. */
  let offerItemId: string | null = null;
  const requestChime = createChimeDebouncer(
    () => effects.chime(),
    opts.debounceMs ?? CHIME_DEBOUNCE_MS,
    opts.now,
  );

  const rememberKnown = (
    target: Set<string>,
    item: Pick<InboxItem, "id" | "kind" | "sessionId" | "requestId">,
  ) => {
    target.add(item.id);
    target.add(attentionEventKey(item));
  };

  const hasKnown = (
    target: Set<string>,
    item: Pick<InboxItem, "id" | "kind" | "sessionId" | "requestId">,
  ): boolean => target.has(item.id) || target.has(attentionEventKey(item));

  const isResolvedInSnapshot = (
    snapshot: Snapshot,
    item: Pick<InboxItem, "id" | "kind" | "sessionId" | "requestId">,
  ): boolean => {
    const eventKey = attentionEventKey(item);
    return snapshot.inbox.some(
      (existing) =>
        (existing.id === item.id || attentionEventKey(existing) === eventKey) &&
        existing.status !== "open",
    );
  };

  const seed = (
    items: InboxItem[],
    except?: Pick<InboxItem, "id" | "kind" | "sessionId" | "requestId">,
  ): Set<string> => {
    const next = new Set<string>();
    const exceptKey = except ? attentionEventKey(except) : null;
    for (const entry of items) {
      const entryKey = attentionEventKey(entry);
      if (except && entry.status === "open" && (entry.id === except.id || entryKey === exceptKey)) {
        continue;
      }
      rememberKnown(next, entry);
      if (entry.status !== "open") {
        resolvedKeys.add(entryKey);
      }
    }
    known = next;
    return next;
  };

  const currentFocused = (): boolean => (effects.isFocused ? effects.isFocused() : lastFocused);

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

  const deliverBlockingAlert = (
    item: InboxItem,
    snapshot: Snapshot,
    raisedAt: number,
    focused: boolean,
  ) => {
    if (!isOpenBlocking(item)) return;
    const eventKey = attentionEventKey(item);
    const notifications = snapshot.settings.notifications;
    if (notifications.sound && !chimedKeys.has(eventKey)) {
      chimedKeys.add(eventKey);
      requestChime();
    }
    deliverNotificationChannel({
      focused,
      toasts: notifications.toasts && !isSuppressedQuestionToast(item),
      browser: notifications.browser,
      sendSystem: () => effects.notify?.(item) === true,
      sendInApp: () => {
        const offerNotifications = offerItemId === null && effects.canOfferNotifications();
        if (offerNotifications) offerItemId = item.id;
        toasts.set(item.id, raisedAt);
        toastMeta.set(item.id, {
          sessionId: item.sessionId ?? null,
          requestId: item.requestId ?? null,
          kind: item.kind,
        });
        effects.showToast(item, { offerNotifications });
      },
    });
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
      const seen = known ?? seed(snapshot.inbox);
      for (const entry of snapshot.inbox) {
        if (entry.status !== "open") {
          rememberKnown(seen, entry);
          resolvedKeys.add(attentionEventKey(entry));
        }
      }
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
            const item = toPendingInboxItem(rec, snapshot);
            const eventKey = attentionEventKey(item);
            if (
              resolvedApprovals.has(itemId) ||
              resolvedKeys.has(eventKey) ||
              isResolvedInSnapshot(snapshot, item)
            ) {
              resolvedApprovals.add(itemId);
              resolvedKeys.add(eventKey);
              rememberKnown(seen, item);
              continue;
            }
            nextPendingIds.add(itemId);
            cacheApprovals.set(itemId, item);
            if (!pendingSeeded) {
              rememberKnown(seen, item);
            } else if (!hasKnown(seen, item)) {
              rememberKnown(seen, item);
              deliverBlockingAlert(item, snapshot, snapshot.seq, focused);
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
        const eventKey = attentionEventKey(item);
        const seen = known ?? seed(snapshot.inbox, item);
        if (
          resolvedApprovals.has(item.id) ||
          resolvedKeys.has(eventKey) ||
          isResolvedInSnapshot(snapshot, item)
        ) {
          resolvedKeys.add(eventKey);
          rememberKnown(seen, item);
          return;
        }
        if (hasKnown(seen, item)) return;
        rememberKnown(seen, item);
        deliverBlockingAlert(item, snapshot, env.seq, currentFocused());
        return;
      }

      if (env.type === "inbox.updated") {
        const item = env.payload.item;
        if (item.status !== "open") {
          resolvedKeys.add(attentionEventKey(item));
          if (known) rememberKnown(known, item);
          if (toasts.has(item.id)) dismiss(item.id);
        }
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
        const eventKey = attentionEventKey(item);
        if (
          resolvedApprovals.has(item.id) ||
          resolvedKeys.has(eventKey) ||
          isResolvedInSnapshot(snapshot, item)
        ) {
          resolvedApprovals.add(item.id);
          resolvedKeys.add(eventKey);
          if (known) rememberKnown(known, item);
          return;
        }
        const seen = known ?? seed(snapshot.inbox, item);
        if (hasKnown(seen, item)) return;
        rememberKnown(seen, item);
        liveApprovals.set(item.id, {
          item,
          seenInCache: cacheApprovals.has(item.id),
          staleOnNextFreshCache: false,
          requestedAtFetchSeq: fetchSeq,
        });
        const focused = currentFocused();
        deliverBlockingAlert(item, snapshot, env.seq, focused);
        updateCues(snapshot, focused);
        return;
      }

      if (env.type === "session.tool_approval.resolved") {
        const parsed = SessionToolApprovalResolvedPayload.safeParse(env.payload);
        if (!parsed.success || parsed.data.status === "pending") return;
        const itemId = toolApprovalInboxId(parsed.data.approvalId);
        const existing =
          liveApprovals.get(itemId)?.item ??
          cacheApprovals.get(itemId) ??
          snapshot.inbox.find((entry) => entry.id === itemId);
        resolvedApprovals.add(itemId);
        known?.add(itemId);
        if (existing) {
          const eventKey = attentionEventKey(existing);
          resolvedKeys.add(eventKey);
          known?.add(eventKey);
        }
        liveApprovals.delete(itemId);
        cacheApprovals.delete(itemId);
        if (toasts.has(itemId)) dismiss(itemId);
        updateCues(snapshot, currentFocused());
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
      resolvedKeys.clear();
      chimedKeys.clear();
      toastMeta.clear();
      visibleQuestion = null;
      offerItemId = null;
      effects.setFavicon(false);
      effects.setBadge?.(0);
      effects.setTitle({ count: 0, flashing: false });
    },
  };
}
