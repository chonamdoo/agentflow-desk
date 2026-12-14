import { clearScopedComposerDraftStorage, sameDraftScope } from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";

export function syncDraftRevocation(origin: string) {
  if (window.opener && history.length === 1) {
    const navigation = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming;
    if (navigation?.type === "navigate") clearScopedComposerDraftStorage();
  }
  if (typeof BroadcastChannel === "undefined") return;
  const channel = new BroadcastChannel(`agentflow.draft-revoked:${origin}`);
  let scope = useConnectionStore.getState().draftScope;
  let receiving = false;
  channel.onmessage = ({ data }: MessageEvent<DraftScope | null>) => {
    if (data && scope && !sameDraftScope(data, scope)) return;
    const connection = useConnectionStore.getState();
    if (connection.auth === "unauthorized") return;
    receiving = true;
    try {
      connection.setAuth("unauthorized");
    } finally {
      receiving = false;
    }
  };
  useConnectionStore.subscribe((next, prev) => {
    if (next.draftScope) scope = next.draftScope;
    if (next.auth !== "unauthorized" || prev.auth === "unauthorized") return;
    if (!receiving) channel.postMessage(scope);
    scope = null;
  });
}
