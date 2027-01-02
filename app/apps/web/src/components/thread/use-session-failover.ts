import type { ProviderFailoverPayload } from "@codeden/contracts";
import { useMemo, useSyncExternalStore } from "react";
import { onLiveEvent } from "@/lib/realtime";
import { useFailoverNoticesStore } from "@/stores/failover-notices";
import { useTranscriptsStore } from "@/stores/transcripts";

export interface SessionFailoverNotice {
  readonly payload: ProviderFailoverPayload;
  readonly history: readonly ProviderFailoverPayload[];
  readonly afterItemId: string | null;
  readonly dismiss: () => void;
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
  let listener: (() => void) | null = null;
  const dismiss = () => {
    if (current === null) return;
    current = null;
    listener?.();
  };
  return {
    current: () => current,
    subscribe: (changed: () => void) => {
      if (archived) return () => {};
      listener = changed;
      const show = (next: ReceivedNotice | null) => {
        current = next;
        changed();
      };
      const stop = onLiveEvent((env) => {
        if (env.type === "provider.failover") {
          if (env.payload.scope !== "session" || env.payload.targetId !== sessionId) return;
          const epoch = useFailoverNoticesStore.getState().epoch;
          const afterItemId = latestItemId(sessionId);
          const prev = current;
          const history =
            prev !== null && prev.epoch === epoch && prev.afterItemId === afterItemId
              ? [...prev.history, env.payload]
              : [env.payload];
          show({
            epoch,
            payload: env.payload,
            history,
            afterItemId,
            dismiss,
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
        listener = null;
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
