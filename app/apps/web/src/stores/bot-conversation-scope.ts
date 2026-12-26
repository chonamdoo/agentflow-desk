import { sameDraftScope, useComposerDraftAuthEpoch } from "./composer-draft-storage";
import { type DraftScope, useConnectionStore } from "./connection";

export function subscribeBotConversationAuthAndScope(handlers: {
  readonly purgeAll: () => void;
  readonly keepAcrossServerRestart?: boolean;
}): () => void {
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
    const hostChanged =
      !handlers.keepAcrossServerRestart && prev.hostInstanceId !== next.hostInstanceId;
    const accountChanged = prev.accountScope !== next.accountScope;
    let draftScopeChanged = false;
    if (next.draftScope !== null) {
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
    }
  });
  return () => {
    unsubscribeEpoch();
    unsubscribeConnection();
  };
}
