import { serverOrigin } from "@/lib/api";
import { sameDraftScope, useComposerDraftAuthEpoch } from "./composer-draft-storage";
import { type DraftScope, useConnectionStore } from "./connection";

export function resolveBotConversationHost(
  hostInstanceId?: string | null,
  origin = serverOrigin,
): string {
  return `${origin}|${hostInstanceId ?? "local"}`;
}

export function subscribeBotConversationAuthAndScope(handlers: {
  readonly purgeAll: () => void;
  readonly rekeyHostSegment?: (fromHost: string, toHost: string) => void;
  readonly purgeOnNullDraftScope?: boolean;
}): () => void {
  const purgeOnNullDraftScope = handlers.purgeOnNullDraftScope ?? false;
  let lastVerifiedDraftScope: DraftScope | null = useConnectionStore.getState().draftScope;
  const unsubscribeEpoch = useComposerDraftAuthEpoch.subscribe(() => {
    lastVerifiedDraftScope = useConnectionStore.getState().draftScope;
    handlers.purgeAll();
  });
  const unsubscribeConnection = useConnectionStore.subscribe((next, prev) => {
    if (next.auth === "unauthorized" || prev.auth === "unauthorized") {
      lastVerifiedDraftScope = next.draftScope;
      handlers.purgeAll();
      return;
    }
    if (prev.auth === "ok" && next.auth !== "ok") {
      lastVerifiedDraftScope = next.draftScope;
      handlers.purgeAll();
      return;
    }
    const hostChanged = prev.hostInstanceId !== next.hostInstanceId;
    const accountChanged = prev.accountScope !== next.accountScope;
    let draftScopeChanged = false;
    if (purgeOnNullDraftScope) {
      draftScopeChanged =
        prev.draftScope !== null &&
        (next.draftScope === null || !sameDraftScope(prev.draftScope, next.draftScope));
    } else if (next.draftScope !== null) {
      if (
        lastVerifiedDraftScope !== null &&
        !sameDraftScope(lastVerifiedDraftScope, next.draftScope)
      ) {
        draftScopeChanged = true;
      }
      lastVerifiedDraftScope = next.draftScope;
    } else if (prev.checkingDrafts && !next.checkingDrafts) {
      draftScopeChanged = true;
    }
    if (
      (hostChanged && (prev.hostInstanceId !== null || next.hostInstanceId === null)) ||
      accountChanged ||
      draftScopeChanged
    ) {
      lastVerifiedDraftScope = next.draftScope;
      handlers.purgeAll();
      return;
    }
    if (hostChanged && prev.hostInstanceId === null && next.hostInstanceId !== null) {
      handlers.rekeyHostSegment?.(
        resolveBotConversationHost(null),
        resolveBotConversationHost(next.hostInstanceId),
      );
    }
  });
  return () => {
    unsubscribeEpoch();
    unsubscribeConnection();
  };
}
