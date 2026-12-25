import {
  CAPABILITIES_SCHEMA,
  type Capabilities,
  type CapabilityState,
  isWorkTaskSession,
  type Session,
  WORK_TASKS_CAPABILITY,
  type WorkTask,
  type WorkTaskBoard,
  type WorkTaskStatus,
} from "@codeden/contracts";
import { skipToken, useQuery } from "@tanstack/react-query";
import type { DsStatusTone } from "@/components/ui/design-system";
import { unreadAnswers, useWorkSeenStore } from "@/stores/work-seen";
import { ApiRequestError, useClient } from "./api";
import type { WorkTasksApi } from "./api/work-tasks-api";
import { isCapabilityAvailable, useCapabilities } from "./capabilities";
import type { MessageKey, MessageParams } from "./i18n";
import { workTasksKey } from "./work-task-events";

export type Translate = (key: MessageKey, params?: MessageParams) => string;

export function workTasksCapability(
  capabilities: Capabilities | undefined,
): CapabilityState | undefined {
  if (capabilities?.schema !== CAPABILITIES_SCHEMA) return undefined;
  return capabilities.items[WORK_TASKS_CAPABILITY];
}

export function workTasksAvailable(capabilities: Capabilities | undefined): boolean {
  return workTasksCapability(capabilities)?.state === "available";
}

export function useWorkTasksAvailable(): boolean {
  return workTasksAvailable(useCapabilities());
}

function workBoardOwnerId(session: Session | undefined): string | null {
  if (!session || session.archivedAt) return null;
  if (session.role === "pm") return session.id;
  return isWorkTaskSession(session) ? (session.parentSessionId ?? null) : null;
}

export interface WorkBoardView {
  ownerId: string | null;
  board: WorkTaskBoard | undefined;
  failed: boolean;
  reload: () => void;
}

const isMissingBoard = (error: unknown) =>
  error instanceof ApiRequestError && (error.status === 404 || error.status === 503);

export function useWorkBoard(session: Session | undefined): WorkBoardView {
  const client = useClient();
  const capabilities = useCapabilities();
  const available = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const api = client.workTasks;
  const ownerId = available && api ? workBoardOwnerId(session) : null;
  const query = useQuery({
    queryKey: workTasksKey(ownerId ?? ""),
    queryFn:
      available && ownerId !== null
        ? () => {
            if (!api || !ownerId) throw new Error("Work tasks are unavailable");
            return api.board(ownerId);
          }
        : skipToken,
    enabled: ownerId !== null,
    staleTime: Number.POSITIVE_INFINITY,
    retry: (count, error) => !isMissingBoard(error) && count < 2,
  });
  const missing = query.isError && isMissingBoard(query.error);
  return {
    ownerId: missing ? null : ownerId,
    board: missing || ownerId === null ? undefined : query.data,
    failed: query.isError && !missing,
    reload: () => void query.refetch(),
  };
}

export function useUnreadAnswers(board: WorkTaskBoard | undefined, viewing: boolean): number {
  const seen = useWorkSeenStore((s) => (board ? s.seen[board.sessionId] : undefined));
  if (!board || viewing) return 0;
  return unreadAnswers(seen, board.pm.answerCount);
}

export const WORK_STATUS_TONE: Record<WorkTaskStatus, DsStatusTone> = {
  not_started: "idle",
  waiting: "idle",
  running: "running",
  needs_review: "needs",
  paused: "human",
  failed: "failed",
  done: "done",
};

export type WorkGroup = "live" | "waiting" | "finished";

const STATUS_GROUP: Record<WorkTaskStatus, WorkGroup> = {
  not_started: "waiting",
  waiting: "waiting",
  running: "live",
  needs_review: "live",
  paused: "live",
  failed: "live",
  done: "finished",
};

export function tasksInGroup(tasks: readonly WorkTask[], group: WorkGroup): WorkTask[] {
  return tasks.filter((task) => STATUS_GROUP[task.status] === group);
}

export function countStatus(tasks: readonly WorkTask[], status: WorkTaskStatus): number {
  return tasks.filter((task) => task.status === status).length;
}

export function hasStartedTasks(board: WorkTaskBoard | undefined): boolean {
  return board?.tasks.some((task) => task.status !== "not_started") ?? false;
}

export function taskForSession(
  board: WorkTaskBoard | undefined,
  sessionId: string,
): WorkTask | undefined {
  return board?.tasks.find((task) => task.sessionId === sessionId);
}

const REASON_KEY: Record<WorkTaskStatus, { fallback: MessageKey } & Record<string, MessageKey>> = {
  not_started: { fallback: "work.reason.plan" },
  waiting: {
    fallback: "work.reason.dependency",
    slot: "work.reason.slot",
    host_hold: "work.reason.hostHold",
  },
  running: { fallback: "work.reason.running" },
  needs_review: {
    fallback: "work.reason.review",
    result: "work.reason.result",
    question: "work.reason.question",
    send: "work.reason.send",
    send_check: "work.reason.sendCheck",
    no_result: "work.reason.noResult",
    start_unknown: "work.reason.startUnknown",
    run_needs_you: "work.reason.runNeedsYou",
    run_blocked: "work.reason.runBlocked",
  },
  paused: {
    fallback: "work.reason.paused",
    estop: "work.reason.estop",
    server_restarted: "work.reason.restarted",
    turn_interrupted: "work.reason.interrupted",
  },
  failed: {
    fallback: "work.reason.failed",
    start_failed: "work.reason.startFailed",
    run_failed: "work.reason.runFailed",
    cancelled: "work.reason.cancelled",
    withdrawn: "work.reason.withdrawn",
  },
  done: { fallback: "work.reason.done" },
};

export function taskLine(task: WorkTask, t: Translate): string {
  const keys = REASON_KEY[task.status];
  const known = task.reason && Object.hasOwn(keys, task.reason) ? keys[task.reason] : undefined;
  if (task.status === "waiting" && !known) {
    const names = task.waitingFor.map((other) => other.title ?? other.ref);
    return names.length > 0
      ? `${t("work.reason.dependency")} · ${names.join(", ")}`
      : t("work.reason.soon");
  }
  const reason = t(known ?? keys.fallback);
  if (task.status === "waiting" || task.status === "not_started") return reason;
  return task.activity?.trim() || reason;
}

export function kindLabel(kind: string | null | undefined, t: Translate): string {
  switch (kind) {
    case "dev":
      return t("work.kindDev");
    case "design":
      return t("work.kindDesign");
    case "ad":
      return t("work.kindAd");
    default:
      return kind?.trim() ?? "";
  }
}

export function completionLabel(completion: string | null | undefined, t: Translate): string {
  if (completion === "human_choice") return t("work.completionChoice");
  if (completion === "human_approval") return t("work.completionApproval");
  return t("work.completionChecks");
}

export function elapsedLabel(task: WorkTask, now: number, t: Translate): string | null {
  const started = task.startedAt ? Date.parse(task.startedAt) : Number.NaN;
  if (!Number.isFinite(started)) return null;
  const ended = task.endedAt ? Date.parse(task.endedAt) : Number.NaN;
  const elapsed = Number.isFinite(ended) ? (task.elapsedMs ?? ended - started) : now - started;
  const total = Math.floor(Math.max(0, elapsed) / 60_000);
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  if (total === 0) return t("work.elapsedShort");
  if (hours === 0) return t("work.elapsedMinutes", { minutes });
  if (minutes === 0) return t("work.elapsedHours", { hours });
  return t("work.elapsedHoursMinutes", { hours, minutes });
}

export interface OpenWork {
  tasks: WorkTask[];
  unread: boolean;
  at: number;
  left?: number;
  retried?: boolean;
}

export async function findOpenWork(
  api: WorkTasksApi | undefined,
  sessionId: string,
): Promise<OpenWork | null> {
  if (!api) return null;
  try {
    const tasks = (await api.board(sessionId)).tasks.filter((task) => task.canPause);
    return tasks.length > 0 ? { tasks, unread: false, at: Date.now() } : null;
  } catch (error) {
    return isMissingBoard(error) ? null : { tasks: [], unread: true, at: Date.now() };
  }
}

export function liveSummary(tasks: readonly WorkTask[], t: Translate): string {
  const parts = (["running", "needs_review", "paused", "failed"] as const).flatMap((status) => {
    const count = countStatus(tasks, status);
    return count > 0 ? [t("work.summaryCount", { count, status: t(`work.status.${status}`) })] : [];
  });
  if (parts.length > 0) return parts.join(" · ");
  return countStatus(tasks, "done") === tasks.length ? t("work.allDone") : t("work.noneStarted");
}

export interface WorkStrip {
  tone: DsStatusTone;
  text: string;
}

export function stripSummary(tasks: readonly WorkTask[], t: Translate): WorkStrip {
  const total = tasks.length;
  const needs = countStatus(tasks, "needs_review");
  if (needs > 0) {
    return { tone: "needs", text: t("work.stripNeeds", { count: needs, total }) };
  }
  const running = countStatus(tasks, "running");
  if (running > 0) return { tone: "running", text: t("work.stripRunning", { count: running }) };
  const paused = countStatus(tasks, "paused");
  if (paused > 0) return { tone: "human", text: t("work.stripPaused", { count: paused }) };
  const failed = countStatus(tasks, "failed");
  if (failed > 0) return { tone: "failed", text: t("work.stripFailed", { count: failed }) };
  return {
    tone: countStatus(tasks, "done") === total ? "done" : "idle",
    text: t("work.stripTotal", { total }),
  };
}

const SPLIT_COMMAND_RE = /^\/swarm(?:\s+([\s\S]*))?$/i;

export function parseSplitDraft(text: string): string | null {
  const match = SPLIT_COMMAND_RE.exec(text);
  return match ? (match[1] ?? "").trim() : null;
}

export function splitRequest(task: string, t: Translate): string {
  return `${t("work.splitRequest")}\n\n${task}`;
}
