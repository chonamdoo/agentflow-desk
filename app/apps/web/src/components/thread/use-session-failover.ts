import type { ProviderFailoverPayload } from "@codeden/contracts";
import { useMemo, useSyncExternalStore } from "react";
import { onLiveEvent } from "@/lib/realtime";
import { useFailoverNoticesStore } from "@/stores/failover-notices";
import { useTranscriptsStore } from "@/stores/transcripts";

export interface SessionFailoverNotice {
  readonly payload: ProviderFailoverPayload;
  readonly afterItemId: string | null;
}

interface ReceivedNotice extends SessionFailoverNotice {
  readonly epoch: number;
}

function latestItemId(sessionId: string): string | null {
  const transcript = useTranscriptsStore.getState().byId[sessionId];
  const rootThreadId = transcript?.rootThreadId;
  if (!transcript || !rootThreadId) return null;
  return (
    transcript.threads[rootThreadId]?.itemIds.findLast(
      (id) => transcript.items[id]?.item.kind !== "followups",
    ) ?? null
  );
}

function createSessionNotices(sessionId: string, archived: boolean) {
  let current: ReceivedNotice | null = null;
  return {
    current: () => current,
    subscribe: (changed: () => void) => {
      if (archived) return () => {};
      const show = (next: ReceivedNotice | null) => {
        current = next;
        changed();
      };
      const stop = onLiveEvent((env) => {
        if (env.type === "provider.failover") {
          if (env.payload.scope !== "session" || env.payload.targetId !== sessionId) return;
          show({
            epoch: useFailoverNoticesStore.getState().epoch,
            payload: env.payload,
            afterItemId: latestItemId(sessionId),
          });
        } else if (env.type === "session.deleted" && env.payload.sessionId === sessionId) {
          show(null);
        } else if (
          (env.type === "session.updated" || env.type === "session.archived") &&
          env.payload.session.id === sessionId &&
          env.payload.session.archivedAt
        ) {
          show(null);
        }
      });
      return () => {
        stop();
        current = null;
      };
    },
  };
}

export function useSessionFailover(
  sessionId: string,
  archived: boolean,
): SessionFailoverNotice | null {
  const epoch = useFailoverNoticesStore((s) => s.epoch);
  const notices = useMemo(() => createSessionNotices(sessionId, archived), [sessionId, archived]);
  const received = useSyncExternalStore(notices.subscribe, notices.current);
  return received?.epoch === epoch ? received : null;
}
