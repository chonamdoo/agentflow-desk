import {
  type WorkTaskBoard,
  WorkTasksUpdatedMessage,
  type WorkTasksUpdatedMessage as WorkTasksUpdatedMessageType,
} from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";

type Listener = (message: WorkTasksUpdatedMessageType) => void;

const listeners = new Set<Listener>();

export function workTasksKey(sessionId: string) {
  return ["work-tasks", sessionId] as const;
}

export function workTaskDetailKey(sessionId: string, taskId: string) {
  return ["work-tasks", sessionId, "task", taskId] as const;
}

export function parseWorkTasksMessage(raw: unknown): WorkTasksUpdatedMessageType | null {
  const parsed = WorkTasksUpdatedMessage.safeParse(raw);
  return parsed.success ? parsed.data : null;
}

export function dispatchWorkTasksMessage(message: WorkTasksUpdatedMessageType): void {
  for (const listener of listeners) listener(message);
}

export function onWorkTasksMessage(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function applyWorkTasksMessage(
  queryClient: QueryClient,
  message: WorkTasksUpdatedMessageType,
): void {
  const key = workTasksKey(message.sessionId);
  const state = queryClient.getQueryState<WorkTaskBoard>(key);
  if (state?.data?.revision === message.revision && state.fetchStatus === "idle") return;
  void queryClient
    .cancelQueries({ queryKey: key })
    .then(() => queryClient.invalidateQueries({ queryKey: key }));
}
