import type { SessionSnapshot, Snapshot, UiLanguage } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import type { CodeDenClient } from "@/lib/api";
import { isClientDisconnected, offlineActionErrorMessage } from "@/lib/offline-guard";
import { snapshotKey, TRANSCRIPT_PAGE_TURNS } from "@/lib/queries";
import {
  evaluateExpressReplyInSnapshots,
  findUserQuestionInSnapshots,
  QUESTION_CHECK_FAILED_NOTICE,
  type QuestionDockPayload,
  type QuestionOutcomeCheckResult,
} from "./question-dock-model";

export function patchInboxRequestStatus(
  queryClient: QueryClient,
  sessionId: string,
  requestId: string,
  nextStatus: "resolved" | "dismissed",
): void {
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
    s
      ? {
          ...s,
          inbox: s.inbox.map((entry) =>
            entry.sessionId === sessionId &&
            entry.requestId === requestId &&
            entry.status === "open"
              ? { ...entry, status: nextStatus }
              : entry,
          ),
        }
      : s,
  );
}

async function fetchLatestSessionSnapshots(
  client: CodeDenClient,
  queryClient: QueryClient,
  sessionId: string,
  itemId?: string,
): Promise<SessionSnapshot[]> {
  const activeQueries = queryClient.getQueryCache().findAll({
    queryKey: ["session", sessionId],
    type: "active",
  });
  if (activeQueries.length > 0) {
    await queryClient.refetchQueries(
      { queryKey: ["session", sessionId], type: "active" },
      { throwOnError: true },
    );
    const snapshots: SessionSnapshot[] = [];
    for (const query of activeQueries) {
      if (query.state.status === "error") {
        throw query.state.error ?? new Error(QUESTION_CHECK_FAILED_NOTICE);
      }
      const data = queryClient.getQueryData<SessionSnapshot>(query.queryKey);
      if (data) snapshots.push(data);
    }
    if (snapshots.length > 0) return snapshots;
  }
  const snapshot = await client.getSessionSnapshot(sessionId, {
    turns: TRANSCRIPT_PAGE_TURNS,
    countEarlier: false,
    ...(itemId ? { item: itemId } : {}),
  });
  return [snapshot];
}

function toCheckErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.trim().length > 0) {
    return `${QUESTION_CHECK_FAILED_NOTICE} (${error.message})`;
  }
  return QUESTION_CHECK_FAILED_NOTICE;
}

export async function recheckRespondQuestionOutcome({
  client,
  queryClient,
  sessionId,
  itemId,
  requestId,
  lang,
}: {
  readonly client: CodeDenClient;
  readonly queryClient: QueryClient;
  readonly sessionId: string;
  readonly itemId: string;
  readonly requestId: string;
  readonly lang: UiLanguage;
}): Promise<QuestionOutcomeCheckResult> {
  if (isClientDisconnected()) {
    return { kind: "error", message: offlineActionErrorMessage(lang) };
  }
  try {
    const snapshots = await fetchLatestSessionSnapshots(client, queryClient, sessionId, itemId);
    const matched = findUserQuestionInSnapshots(snapshots, itemId, requestId);
    void queryClient.refetchQueries({ queryKey: snapshotKey, type: "active" }).catch(() => {});
    if (!matched) {
      return { kind: "missing" };
    }
    if (matched.status !== "in_progress") {
      patchInboxRequestStatus(
        queryClient,
        sessionId,
        requestId,
        matched.status === "declined" ? "dismissed" : "resolved",
      );
      return { kind: "settled", item: matched };
    }
    return { kind: "open" };
  } catch (error) {
    return { kind: "error", message: toCheckErrorMessage(error) };
  }
}

export async function recheckExpressQuestionOutcome({
  client,
  queryClient,
  sessionId,
  messageId,
  payload,
  lang,
}: {
  readonly client: CodeDenClient;
  readonly queryClient: QueryClient;
  readonly sessionId: string;
  readonly messageId: string;
  readonly payload: QuestionDockPayload;
  readonly lang: UiLanguage;
}): Promise<QuestionOutcomeCheckResult> {
  if (isClientDisconnected()) {
    return { kind: "error", message: offlineActionErrorMessage(lang) };
  }
  try {
    const snapshots = await fetchLatestSessionSnapshots(client, queryClient, sessionId, messageId);
    const status = evaluateExpressReplyInSnapshots(snapshots, messageId, payload);
    if (status === "settled") return { kind: "settled" };
    if (status === "missing") return { kind: "missing" };
    return { kind: "open" };
  } catch (error) {
    return { kind: "error", message: toCheckErrorMessage(error) };
  }
}
