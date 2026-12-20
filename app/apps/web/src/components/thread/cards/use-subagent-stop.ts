import type { ItemOf } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { useProjectArchived, useSessionLookup } from "@/lib/queries";
import {
  resolveControllableSubagentId,
  type SubagentStopPhase,
  subagentStopErrorFeedback,
  subagentStopSuccessFeedback,
} from "@/lib/transcript/subagent-control";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";

export interface UseSubagentStopResult {
  readonly canStop: boolean;
  readonly stopPhase: SubagentStopPhase | undefined;
  readonly requestStop: () => Promise<void>;
}

export function useSubagentStop(
  sessionId: string,
  item: ItemOf<"subagent"> | undefined,
): UseSubagentStopResult {
  const client = useClient();
  const queryClient = useQueryClient();
  const { session } = useSessionLookup(sessionId);
  const archived = useProjectArchived(session?.projectId);
  const transcript = useTranscriptsStore((s) => s.byId[sessionId]);
  const stopPhase = useTranscriptsStore((s) =>
    item ? s.subagentStopStatus[sessionId]?.[item.id] : undefined,
  );
  const connected = useConnectionStore(
    (s) => s.socket === "open" && !s.disconnected && s.auth !== "unauthorized",
  );
  const viewOnly = useConnectionStore((s) => s.viewOnly);

  const controlId = item
    ? resolveControllableSubagentId({
        item,
        sessionId,
        transcript,
        session,
        archived,
        connected,
        viewOnly,
        stopPhase,
      })
    : null;

  const requestStop = useCallback(async () => {
    if (!item) return;
    const store = useTranscriptsStore.getState();
    const conn = useConnectionStore.getState();
    const liveTranscript = store.byId[sessionId];
    const liveEntry = liveTranscript?.items[item.id];
    const liveItem = liveEntry?.item.kind === "subagent" ? liveEntry.item : item;
    const liveStopPhase = store.subagentStopStatus[sessionId]?.[item.id];
    const liveControlId = resolveControllableSubagentId({
      item: liveItem,
      sessionId,
      transcript: liveTranscript,
      session,
      archived,
      connected: conn.socket === "open" && !conn.disconnected && conn.auth !== "unauthorized",
      viewOnly: conn.viewOnly,
      stopPhase: liveStopPhase,
    });
    if (!liveControlId) return;

    store.setSubagentStopStatus(sessionId, item.id, "stopping");
    try {
      const response = await client.stopSubagent(sessionId, {
        itemId: item.id,
        controlId: liveControlId,
      });
      const feedback = subagentStopSuccessFeedback(response.status);
      const after = useTranscriptsStore.getState();
      after.invalidateSubagentControl(sessionId, item.id, liveControlId);
      const latestItem = after.byId[sessionId]?.items[item.id]?.item;
      if (latestItem?.kind === "subagent" && latestItem.status === "in_progress") {
        after.setSubagentStopStatus(sessionId, item.id, response.status);
      } else {
        after.setSubagentStopStatus(sessionId, item.id, null);
      }
      if (feedback.tone === "warning") {
        toast.warning(feedback.message);
      } else {
        toast.info(feedback.message);
      }
      if (feedback.refreshTranscript) {
        void queryClient.invalidateQueries({ queryKey: ["transcript", sessionId] });
      }
    } catch (error) {
      const feedback = subagentStopErrorFeedback(error);
      const after = useTranscriptsStore.getState();
      if (feedback.invalidateControl) {
        after.invalidateSubagentControl(sessionId, item.id, liveControlId);
      }
      after.setSubagentStopStatus(sessionId, item.id, null);
      if (feedback.tone === "warning") {
        toast.warning(feedback.message);
      } else {
        toast.error(feedback.message);
      }
      if (feedback.refreshTranscript) {
        void queryClient.invalidateQueries({ queryKey: ["transcript", sessionId] });
      }
    }
  }, [archived, client, item, queryClient, session, sessionId]);

  return {
    canStop: controlId !== null,
    stopPhase,
    requestStop,
  };
}
