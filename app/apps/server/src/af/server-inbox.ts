import { randomUUID } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import type { InboxItem } from "@codeden/contracts";
import type { InboxSnapshot } from "../realtime/hub";
import type { AppServices } from "../services/container";
import { type AfInboxState, computeMergedAfInbox, mergeInboxItems } from "./inbox";

export interface AfInboxBridgeDeps {
  readonly services: AppServices;
  readonly broadcastInbox: (snapshot: () => InboxSnapshot, unchanged?: boolean) => void;
  readonly observePr: boolean;
  readonly log: (message: string) => void;
  readonly inboxState?: AfInboxState;
  readonly isInboxReady?: () => boolean;
}

export function createAfInboxBridge({
  services,
  broadcastInbox,
  observePr,
  log,
  inboxState,
  isInboxReady,
}: AfInboxBridgeDeps) {
  const inboxServerId = randomUUID();
  let inboxRevision = 0;
  const sentAfInboxIds = new Set<string>();
  const openInbox = { status: "open" } as const;
  let lastAfInbox: InboxItem[] = [];
  let rebuildWithInboxUpdate: number | undefined;

  const readAfInbox = () => {
    if (isInboxReady && !isInboxReady()) return [];
    const items = computeMergedAfInbox(services, openInbox, undefined, { state: inboxState });
    if (services.projectionDb.needsRebuildSnapshot()) {
      const { rebuildCount } = services.projectionDb.getStats();
      if (rebuildWithInboxUpdate !== rebuildCount) {
        if (isDeepStrictEqual(items, lastAfInbox)) {
          throw new Error("Rebuilt AF projection is waiting for a board snapshot");
        }
        rebuildWithInboxUpdate = rebuildCount;
      }
    }
    lastAfInbox = items;
    return lastAfInbox;
  };

  const readAfInboxForHttp = () => {
    try {
      return { items: readAfInbox(), live: true };
    } catch (error) {
      log(`AF inbox read failed: ${String(error)}`);
      return { items: lastAfInbox, live: false };
    }
  };

  const inboxItems = (afItems: InboxItem[]) =>
    mergeInboxItems(services.inbox.list(openInbox), afItems);

  const snapshot = (afItems = readAfInbox(), items = inboxItems(afItems)): InboxSnapshot => {
    for (const { id } of afItems) sentAfInboxIds.add(id);
    inboxRevision += 1;
    return { items, afInboxVersion: { serverId: inboxServerId, revision: inboxRevision } };
  };

  let publishedAfInbox = readAfInboxForHttp().items;

  const publish = () => {
    const afItems = readAfInbox();
    const items = inboxItems(afItems);
    const currentIds = new Set(afItems.map(({ id }) => id));
    const removedSinceSnapshot = [...sentAfInboxIds].some((id) => !currentIds.has(id));
    const changed = removedSinceSnapshot || !isDeepStrictEqual(publishedAfInbox, afItems);
    if (!changed) {
      broadcastInbox(() => snapshot(afItems, items), true);
      return;
    }
    publishedAfInbox = afItems;
    sentAfInboxIds.clear();
    broadcastInbox(() => snapshot(afItems, items));
  };

  const stopPrObserverInbox = services.prObserver.onInboxChange(publish);
  if (observePr) services.prObserver.start();
  const stopProjectionInbox = services.projectionDb.onChange(() => {
    try {
      publish();
    } catch (error) {
      services.prObserver.queueInboxChange(publish);
      log(`AF inbox publication failed: ${String(error)}`);
    }
  });

  return {
    snapshot,
    httpSnapshot: () => {
      const af = readAfInboxForHttp();
      return af.live ? snapshot(af.items) : { items: inboxItems(af.items) };
    },
    httpCount: () => readAfInboxForHttp().items.length,
    publish,
    stop: () => {
      stopProjectionInbox();
      stopPrObserverInbox();
    },
  };
}
