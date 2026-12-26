import type { ItemOf, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { snapshotKey, useProjectArchived, useSessionLookup } from "@/lib/queries";
import {
  hasDuplicateSubagentControlId,
  resolveControllableSubagentId,
  type SubagentStopPhase,
  subagentStopErrorFeedback,
  subagentStopSuccessFeedback,
  validateSubagentControlId,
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
  const stopPhase = useTranscriptsStore((s) =>
    item ? s.subagentStopStatus[sessionId]?.[item.id]?.phase : undefined,
  );
  const connected = useConnectionStore(
    (s) => s.socket === "open" && !s.disconnected && s.auth !== "unauthorized",
  );
  const viewOnly = useConnectionStore((s) => s.viewOnly);

  const candidateControlId = item ? validateSubagentControlId(item, sessionId) : null;
  const hasDuplicateControlId = useTranscriptsStore((s) =>
    item && candidateControlId
      ? hasDuplicateSubagentControlId(s.byId[sessionId], item.id, candidateControlId)
      : false,
  );

  const canStop =
    candidateControlId !== null &&
    !hasDuplicateControlId &&
    connected &&
    !viewOnly &&
    !archived &&
    session?.archivedAt == null &&
    session?.autonomy !== "read_only" &&
    stopPhase === undefined;

  const requestStop = useCallback(async () => {
    if (!item) return;
    const store = useTranscriptsStore.getState();
    const conn = useConnectionStore.getState();
    const liveTranscript = store.byId[sessionId];
    const liveEntry = liveTranscript?.items[item.id];
    const liveItem = liveEntry?.item.kind === "subagent" ? liveEntry.item : item;
    const liveStopPhase = store.subagentStopStatus[sessionId]?.[item.id]?.phase;
    const cachedSnapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
    const liveSession = cachedSnapshot?.sessions.find((s) => s.id === sessionId) ?? session;
    const liveProjectId = liveSession?.projectId;
    const liveArchived =
      liveProjectId != null
        ? Boolean(cachedSnapshot?.projects.find((p) => p.id === liveProjectId)?.archivedAt) ||
          archived
        : archived;
    const liveControlId = resolveControllableSubagentId({
      item: liveItem,
      sessionId,
      transcript: liveTranscript,
      session: liveSession,
      archived: liveArchived,
      connected: conn.socket === "open" && !conn.disconnected && conn.auth !== "unauthorized",
      viewOnly: conn.viewOnly,
      stopPhase: liveStopPhase,
    });
    if (!liveControlId) return;

    store.setSubagentStopStatus(sessionId, item.id, "stopping", liveControlId);
    try {
      const response = await client.stopSubagent(sessionId, {
        itemId: item.id,
        controlId: liveControlId,
      });
      const feedback = subagentStopSuccessFeedback(response.status);
      const after = useTranscriptsStore.getState();
      after.invalidateSubagentControl(sessionId, item.id, liveControlId);
      const latestItem = after.byId[sessionId]?.items[item.id]?.item;
      const currentControlId = after.subagentStopStatus[sessionId]?.[item.id]?.controlId;
      const isStaleControl = currentControlId !== undefined && currentControlId !== liveControlId;
      if (latestItem?.kind === "subagent" && latestItem.status === "in_progress") {
        after.setSubagentStopStatus(sessionId, item.id, response.status, liveControlId);
      } else {
        after.setSubagentStopStatus(sessionId, item.id, null, liveControlId);
      }
      if (
        isStaleControl &&
        latestItem?.kind === "subagent" &&
        latestItem.status === "in_progress"
      ) {
        return;
      }
      if (feedback.tone === "warning") {
        toast.warning(feedback.message);
      } else {
        toast.info(feedback.message);
      }
      if (feedback.refreshTranscript) {
        void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
      }
    } catch (error) {
      const feedback = subagentStopErrorFeedback(error);
      const after = useTranscriptsStore.getState();
      if (feedback.invalidateControl) {
        after.invalidateSubagentControl(sessionId, item.id, liveControlId);
      }
      const latestItem = after.byId[sessionId]?.items[item.id]?.item;
      const currentControlId = after.subagentStopStatus[sessionId]?.[item.id]?.controlId;
      const isStaleControl = currentControlId !== undefined && currentControlId !== liveControlId;
      after.setSubagentStopStatus(sessionId, item.id, null, liveControlId);
      if (
        isStaleControl &&
        latestItem?.kind === "subagent" &&
        latestItem.status === "in_progress"
      ) {
        return;
      }
      if (feedback.tone === "warning") {
        toast.warning(feedback.message);
      } else {
        toast.error(feedback.message);
      }
      if (feedback.refreshTranscript) {
        void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
      }
    }
  }, [archived, client, item, queryClient, session, sessionId]);

  return {
    canStop,
    stopPhase,
    requestStop,
  };
}
