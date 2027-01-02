import type { ItemOf, RuntimeResponse, Session } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowLeft, MoreHorizontal, Pause, Play } from "lucide-react";
import { type KeyboardEvent, type MouseEvent, useMemo, useRef, useState } from "react";
import { QueryErrorAlert } from "@/components/common/query-error-alert";
import { NaraMark, NaraNote } from "@/components/nara";
import { AskCardActions, AskCardHeader, AskCardSurface } from "@/components/nara/nara-ask";
import { Markdown } from "@/components/thread/markdown";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  createOfflineApiError,
  isClientDisconnected,
  useClientDisconnected,
} from "@/lib/offline-guard";
import {
  extractWorkTaskDecisionModel,
  fetchPmWorkTaskDetail,
  fetchPmWorkTasks,
  formatRequestContentSummary,
  formatWorkTaskElapsedKo,
  hasUnobservedField,
  isTeamLimitStopped,
  isWorkTaskSession,
  pausePmWorkTask,
  pmWorkTasksKeys,
  readPmAnswerCountSeen,
  recordPmAnswerCountSeen,
  resolveWorkTaskSessionAccess,
  resumePmWorkTask,
  summarizeTeamChildrenParts,
  teamStateMeta,
  teamStopReasonLabelKo,
  type WorkTaskItem,
  type WorkTaskRequestDetail,
  type WorkTaskSessionAccess,
  type WorkTaskTone,
  workTaskErrorMessageKo,
  workTaskReadErrorMessageKo,
  workTaskRespondErrorMessageKo,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import { snapshotKey, useProjectArchived, useSession } from "@/lib/queries";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { PmWorkTasksMobileTrigger, WorkTaskEvidenceCard } from "./pm-work-tasks-panel";

function statusToneClass(tone: WorkTaskTone): string {
  if (tone === "needs") {
    return "border-[var(--needs,var(--status-waiting))]/40 bg-[var(--needs,var(--status-waiting))]/10 text-[var(--needs,var(--status-waiting))]";
  }
  if (tone === "running") {
    return "border-[var(--running,var(--status-running))]/40 bg-[var(--running,var(--status-running))]/10 text-[var(--running,var(--status-running))]";
  }
  if (tone === "done") {
    return "border-[var(--done,var(--status-done))]/40 bg-[var(--done,var(--status-done))]/10 text-[var(--done,var(--status-done))]";
  }
  if (tone === "failed") {
    return "border-[var(--failed,var(--status-failed))]/40 bg-[var(--failed,var(--status-failed))]/10 text-[var(--failed,var(--status-failed))]";
  }
  return "border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--fg2,var(--muted-foreground))]";
}

function latestWorkTaskTodos(
  transcript: TranscriptState | undefined,
): ItemOf<"todo_list">["todos"] | null {
  if (!transcript?.rootThreadId) return null;
  const rootThread = transcript.threads[transcript.rootThreadId];
  if (!rootThread) return null;
  for (let i = rootThread.itemIds.length - 1; i >= 0; i -= 1) {
    const id = rootThread.itemIds[i];
    if (!id) continue;
    const entry = transcript.items[id];
    if (!entry || entry.threadId !== transcript.rootThreadId || entry.item.kind !== "todo_list") {
      continue;
    }
    return entry.item.todos.length > 0 ? entry.item.todos : null;
  }
  return null;
}

export interface WorkTaskSessionState {
  readonly isWorkTask: boolean;
  readonly parentSessionId: string | null;
  readonly access: WorkTaskSessionAccess | null;
  readonly pmAnswerCount: number | null;
  readonly pmUnreadCount: number;
  readonly listError: unknown;
  readonly listFetching: boolean;
  readonly refetchList: () => Promise<unknown>;
}

export function useWorkTaskSessionState(session: Session | undefined): WorkTaskSessionState {
  const isWorkTask = isWorkTaskSession(session);
  const capabilityAvailable = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const parentSessionId = isWorkTask ? (session?.parentSessionId ?? null) : null;
  const parentSession = useSession(parentSessionId ?? undefined);
  const projectArchived = useProjectArchived(session?.projectId);
  const offline = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const isDraftLocked = useConnectionStore((s) => draftsLocked(s));

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(parentSessionId ?? ""),
    queryFn: ({ signal }) => fetchPmWorkTasks(parentSessionId ?? "", signal),
    enabled: Boolean(isWorkTask && capabilityAvailable && parentSessionId),
    retry: false,
  });

  if (!isWorkTask || !session) {
    return {
      isWorkTask: false,
      parentSessionId: null,
      access: null,
      pmAnswerCount: null,
      pmUnreadCount: 0,
      listError: null,
      listFetching: false,
      refetchList: async () => undefined,
    };
  }

  const listStatus =
    !capabilityAvailable || !parentSessionId
      ? "idle"
      : listQuery.isError
        ? "error"
        : listQuery.data
          ? "success"
          : "loading";

  const access = resolveWorkTaskSessionAccess({
    session,
    parentSession,
    capabilityAvailable,
    listStatus,
    listData: listQuery.data,
    viewOnly,
    offline,
    hostMode,
    draftsLocked: isDraftLocked,
    projectArchived,
  });

  const verifiedList =
    listQuery.data &&
    parentSessionId &&
    listQuery.data.sessionId === parentSessionId &&
    listQuery.data.projectId === session.projectId
      ? listQuery.data
      : null;
  const pmAnswerCount = verifiedList ? verifiedList.pm.answerCount : null;
  const seenCount = parentSessionId ? readPmAnswerCountSeen(parentSessionId) : null;
  const pmUnreadCount =
    pmAnswerCount !== null && seenCount !== null ? Math.max(0, pmAnswerCount - seenCount) : 0;

  return {
    isWorkTask: true,
    parentSessionId,
    access,
    pmAnswerCount,
    pmUnreadCount,
    listError: listQuery.isError ? listQuery.error : null,
    listFetching: listQuery.isFetching,
    refetchList: () => listQuery.refetch(),
  };
}

export function WorkTaskSessionBar({
  session,
  state,
}: {
  session: Session;
  state: WorkTaskSessionState;
}) {
  const queryClient = useQueryClient();
  const transcript = useTranscriptsStore((s) => s.byId[session.id]);
  const liveTodos = useMemo(() => latestWorkTaskTodos(transcript), [transcript]);
  const [actionError, setActionError] = useState<string | null>(null);
  const [syncedSessionId, setSyncedSessionId] = useState(session.id);
  const activeSessionIdRef = useRef(session.id);
  activeSessionIdRef.current = session.id;

  if (syncedSessionId !== session.id) {
    setSyncedSessionId(session.id);
    setActionError(null);
  }

  const task = state.access?.verifiedTask ?? null;
  const parentSessionId = state.parentSessionId;
  const canMutate = Boolean(state.access?.canMutate && task && parentSessionId);

  const actionMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      mode,
      targetParentId,
      targetTaskId,
      targetSessionId,
      guard,
    }: {
      mode: "pause" | "resume";
      targetParentId: string;
      targetTaskId: string;
      targetSessionId: string;
      guard: ReturnType<typeof captureConnectionResponseGuard>;
    }) => {
      const conn = useConnectionStore.getState();
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError("ko"));
      if (conn.viewOnly || conn.hostMode !== "normal" || draftsLocked(conn)) {
        return Promise.reject(new Error("지금 상태에서는 작업 상태를 바꿀 수 없어요."));
      }
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        activeSessionIdRef.current !== targetSessionId
      ) {
        return Promise.reject(new DOMException("Target session changed", "AbortError"));
      }
      return mode === "pause"
        ? pausePmWorkTask(targetParentId, targetTaskId)
        : resumePmWorkTask(targetParentId, targetTaskId);
    },
    onMutate: () => setActionError(null),
    onSuccess: async (_data, { targetParentId, targetTaskId, guard }) => {
      if (!isConnectionResponseGuardCurrent(guard)) return;
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.list(targetParentId) }),
        queryClient.invalidateQueries({
          queryKey: pmWorkTasksKeys.detail(targetParentId, targetTaskId),
        }),
      ]);
    },
    onError: (error, { targetSessionId, guard }) => {
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        activeSessionIdRef.current !== targetSessionId
      ) {
        return;
      }
      if (error instanceof DOMException && error.name === "AbortError") return;
      setActionError(workTaskErrorMessageKo(error));
    },
  });

  if (!state.isWorkTask || !state.access) return null;

  const statusBadge = task
    ? workTaskStatusMeta(task.status, task.reason)
    : state.access.isPriorAttempt
      ? { labelKo: "이전 시도 · 읽기 전용", tone: "idle" as const }
      : state.access.blockReason === "loading"
        ? { labelKo: "확인 중…", tone: "idle" as const }
        : state.access.blockReason === "capability_disabled"
          ? { labelKo: "기능 꺼짐", tone: "idle" as const }
          : { labelKo: "확인 필요", tone: "needs" as const };
  const elapsed = task ? formatWorkTaskElapsedKo(task.elapsedMs) : null;
  const doneTodos = liveTodos ? liveTodos.filter((item) => item.status === "completed").length : 0;
  const limitStopped = isTeamLimitStopped(task?.team);
  const teamState = task?.team ? teamStateMeta(task.team.state) : null;
  const teamStopLabel = task?.team ? teamStopReasonLabelKo(task.team.stopReason) : null;
  const teamMemberParts = task ? summarizeTeamChildrenParts(task.children, task.unobserved) : [];
  const unobservedTodo = task ? hasUnobservedField(task.unobserved, "todo") : false;
  const unobservedFiles = task ? hasUnobservedField(task.unobserved, "changedFiles") : false;

  return (
    <div
      data-testid="work-task-session-bar"
      className="shrink-0 border-b border-[var(--line)] bg-[var(--bg)]"
    >
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 px-3 py-2 md:px-6">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          {parentSessionId ? (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: parentSessionId }}
              data-testid="work-task-back-to-pm"
              onClick={() => {
                if (state.pmAnswerCount !== null) {
                  recordPmAnswerCountSeen(parentSessionId, state.pmAnswerCount);
                }
              }}
              className="nara-focus-inset inline-flex min-h-8 shrink-0 items-center gap-1.5 rounded-[var(--r-md)] px-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:min-h-11"
            >
              <ArrowLeft className="size-3.5 shrink-0" aria-hidden="true" />
              <span>PM 대화</span>
              {state.pmUnreadCount > 0 ? (
                <span
                  data-testid="work-task-back-to-pm-count"
                  className="inline-flex min-w-4 items-center justify-center rounded-[var(--r-pill)] bg-[var(--action)] px-1.5 text-[length:var(--t-3xs)] font-semibold tabular-nums text-[var(--action-ink)]"
                >
                  +{state.pmUnreadCount}
                </span>
              ) : null}
            </Link>
          ) : null}
          <span
            data-testid="work-task-session-status"
            className={cn(
              "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 text-[length:var(--t-3xs)] font-medium",
              statusToneClass(statusBadge.tone),
            )}
          >
            {statusBadge.labelKo}
          </span>
          {task ? (
            <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-[length:var(--t-3xs)] text-[var(--fg3)]">
              <span>{task.provider}</span>
              {task.todo ? (
                <span className="tabular-nums">
                  할 일 {task.todo.done}/{task.todo.total}
                </span>
              ) : unobservedTodo ? (
                <span>할 일 확인할 수 없음</span>
              ) : null}
              {elapsed ? <span className="tabular-nums">{elapsed}</span> : null}
              {task.changedFiles !== null ? (
                <span className="tabular-nums">바뀐 파일 {task.changedFiles}</span>
              ) : unobservedFiles ? (
                <span>바뀐 파일 확인할 수 없음</span>
              ) : null}
              {teamState || teamMemberParts.length > 0 ? (
                <span
                  data-testid="work-task-session-team"
                  className="font-medium text-[var(--fg2)]"
                >
                  {[
                    ...(teamState ? [teamState.labelKo] : ["팀원"]),
                    ...(teamStopLabel ? [teamStopLabel] : []),
                    ...teamMemberParts,
                  ].join(" · ")}
                </span>
              ) : null}
              {task.waitingFor.length > 0 ? (
                <span>기다림: {task.waitingFor.map((item) => item.title).join(", ")}</span>
              ) : null}
            </div>
          ) : null}
        </div>

        {task && parentSessionId && limitStopped ? (
          (() => {
            const continueBlockedReason = !task.canResume
              ? task.status === "needs_review"
                ? "먼저 확인 요청에 답해야 이어 할 수 있어요"
                : task.waitingFor.length > 0
                  ? "선행 작업이 끝난 뒤 이어 할 수 있어요"
                  : "지금은 이어 할 수 없는 상태예요"
              : null;
            return (
              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                {continueBlockedReason ? (
                  <span
                    data-testid="work-task-session-continue-reason"
                    className="text-[length:var(--t-3xs)] text-[var(--fg3)]"
                  >
                    {continueBlockedReason}
                  </span>
                ) : null}
                <Button
                  type="button"
                  variant="default"
                  size="xs"
                  data-testid="work-task-session-continue"
                  disabled={!canMutate || !task.canResume || actionMutation.isPending}
                  title={continueBlockedReason ?? undefined}
                  onClick={() => {
                    if (!canMutate || !task.canResume || actionMutation.isPending) return;
                    actionMutation.mutate({
                      mode: "resume",
                      targetParentId: parentSessionId,
                      targetTaskId: task.id,
                      targetSessionId: session.id,
                      guard: captureConnectionResponseGuard(),
                    });
                  }}
                  className="min-h-8 shrink-0 pointer-coarse:min-h-11"
                >
                  <Play className="size-3" aria-hidden="true" />
                  <span>이어 하기</span>
                </Button>
              </div>
            );
          })()
        ) : task && parentSessionId && (task.canPause || task.canResume) ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                data-testid={`pm-task-more-${task.id}`}
                aria-label="작업 관리"
                className="size-8 shrink-0 text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:size-11"
              >
                <MoreHorizontal className="size-4" aria-hidden="true" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {task.canPause ? (
                <DropdownMenuItem
                  data-testid={`pm-task-menu-pause-${task.id}`}
                  disabled={!canMutate || actionMutation.isPending}
                  onSelect={() => {
                    if (!canMutate || actionMutation.isPending) return;
                    actionMutation.mutate({
                      mode: "pause",
                      targetParentId: parentSessionId,
                      targetTaskId: task.id,
                      targetSessionId: session.id,
                      guard: captureConnectionResponseGuard(),
                    });
                  }}
                >
                  <Pause className="size-3.5" aria-hidden="true" />
                  <span>멈추기</span>
                </DropdownMenuItem>
              ) : null}
              {task.canResume ? (
                <DropdownMenuItem
                  data-testid={`pm-task-menu-resume-${task.id}`}
                  disabled={!canMutate || actionMutation.isPending}
                  onSelect={() => {
                    if (!canMutate || actionMutation.isPending) return;
                    actionMutation.mutate({
                      mode: "resume",
                      targetParentId: parentSessionId,
                      targetTaskId: task.id,
                      targetSessionId: session.id,
                      guard: captureConnectionResponseGuard(),
                    });
                  }}
                >
                  <Play className="size-3.5" aria-hidden="true" />
                  <span>이어 가기</span>
                </DropdownMenuItem>
              ) : null}
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
      </div>

      {task && liveTodos && liveTodos.length > 0 ? (
        <section
          data-testid={`pm-work-task-todos-${task.id}`}
          aria-label="할 일"
          className="border-t border-[var(--line)] px-3 py-2 md:px-6"
        >
          <div className="mx-auto flex w-full max-w-[680px] flex-col gap-1.5">
            <div className="flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
              <span>할 일</span>
              <span>
                {doneTodos}/{liveTodos.length}
              </span>
            </div>
            <div className="flex h-1 gap-1 overflow-hidden rounded-[var(--r-pill)]">
              {liveTodos.map((item, idx) => (
                <span
                  key={`${item.id ?? item.text}-${idx}`}
                  className={cn(
                    "flex-1 rounded-[var(--r-pill)]",
                    item.status === "completed"
                      ? "bg-[var(--done,var(--status-done))]"
                      : item.status === "in_progress"
                        ? "bg-[var(--fg)]"
                        : "bg-[var(--s3)]",
                  )}
                />
              ))}
            </div>
            <ul className="divide-y divide-[var(--line)]">
              {liveTodos.map((item, idx) => {
                const markState =
                  item.status === "completed"
                    ? "checked"
                    : item.status === "in_progress"
                      ? "busy"
                      : "empty";
                const stateLabel =
                  item.status === "completed"
                    ? "완료"
                    : item.status === "in_progress"
                      ? "진행"
                      : "대기";
                return (
                  <li
                    key={`${item.id ?? item.text}-${idx}`}
                    data-state={item.status}
                    className={cn(
                      "flex items-center gap-2 py-1 text-[length:var(--t-2xs)]",
                      item.status === "completed" ? "text-[var(--fg3)]" : "text-[var(--fg)]",
                    )}
                  >
                    <NaraMark state={markState} />
                    <span className="min-w-0 flex-1 break-words">{item.text}</span>
                    <span className="shrink-0 text-[var(--fg3)]">{stateLabel}</span>
                  </li>
                );
              })}
            </ul>
          </div>
        </section>
      ) : null}

      {state.listError ? (
        <div className="border-t border-[var(--line)] px-3 py-2 md:px-6">
          <QueryErrorAlert
            testId="work-task-session-error"
            title={workTaskReadErrorMessageKo(state.listError)}
            hint="작업 상태를 확인해야 메시지를 보내거나 요청에 답할 수 있어요."
            retryLabel="다시 확인"
            retrying={state.listFetching}
            onRetry={() => void state.refetchList()}
          />
        </div>
      ) : null}

      {actionError ? (
        <p
          role="alert"
          data-testid="work-task-action-error"
          className="border-t border-[var(--line)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--failed)] md:px-6"
        >
          {actionError}
        </p>
      ) : null}
    </div>
  );
}

function SafeWorkContentPreview({
  format,
  content,
}: {
  format: "markdown" | "html" | "svg";
  content: string;
}) {
  if (!content.trim()) return null;
  if (format === "markdown") {
    return (
      <div className="rounded-[var(--r-md)] bg-[var(--well,var(--sunk))] px-3 py-2 text-[length:var(--t-ui)] text-[var(--fg)]">
        <Markdown>{content}</Markdown>
      </div>
    );
  }
  return (
    <pre className="max-h-48 overflow-auto rounded-[var(--r-md)] bg-[var(--well,var(--sunk))] px-3 py-2 font-mono text-[length:var(--t-2xs)] whitespace-pre-wrap break-words text-[var(--fg)]">
      {content}
    </pre>
  );
}

function WorkTaskRequestPanel({
  session,
  parentSessionId,
  task,
  request,
  canMutate,
  blockMessage,
}: {
  session: Session;
  parentSessionId: string;
  task: WorkTaskItem;
  request: WorkTaskRequestDetail;
  canMutate: boolean;
  blockMessage: string | null;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const scopeKey = `${parentSessionId}:${session.id}:${task.id}:${request.id}`;
  const [syncedScope, setSyncedScope] = useState(scopeKey);
  const [selectedChoice, setSelectedChoice] = useState<string>(request.options[0]?.id ?? "");
  const [answerText, setAnswerText] = useState("");
  const [revisionNote, setRevisionNote] = useState("");
  const [errorText, setErrorText] = useState<string | null>(null);
  const responding = useRef(false);
  const activeScopeRef = useRef(scopeKey);
  activeScopeRef.current = scopeKey;

  if (syncedScope !== scopeKey) {
    setSyncedScope(scopeKey);
    setSelectedChoice(request.options[0]?.id ?? "");
    setAnswerText("");
    setRevisionNote("");
    setErrorText(null);
  }

  const respondMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      targetSessionId,
      targetRequestId,
      response,
      guard,
      expectedScope,
    }: {
      targetSessionId: string;
      targetRequestId: string;
      response: RuntimeResponse;
      guard: ReturnType<typeof captureConnectionResponseGuard>;
      expectedScope: string;
    }) => {
      const conn = useConnectionStore.getState();
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError("ko"));
      if (conn.viewOnly || conn.hostMode !== "normal" || draftsLocked(conn)) {
        return Promise.reject(new Error("지금 상태에서는 요청을 처리할 수 없어요."));
      }
      if (!isConnectionResponseGuardCurrent(guard) || activeScopeRef.current !== expectedScope) {
        return Promise.reject(new DOMException("Target request changed", "AbortError"));
      }
      return client.respond(targetSessionId, targetRequestId, response);
    },
    onMutate: () => setErrorText(null),
    onSuccess: async (_data, { targetSessionId, guard, expectedScope }) => {
      if (!isConnectionResponseGuardCurrent(guard)) return;
      if (activeScopeRef.current === expectedScope) {
        setAnswerText("");
        setRevisionNote("");
      }
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.all(parentSessionId) }),
        queryClient.invalidateQueries({ queryKey: snapshotKey }),
        queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] }),
      ]);
    },
    onError: (error, { guard, expectedScope }) => {
      responding.current = false;
      if (!isConnectionResponseGuardCurrent(guard) || activeScopeRef.current !== expectedScope) {
        return;
      }
      if (error instanceof DOMException && error.name === "AbortError") return;
      setErrorText(workTaskRespondErrorMessageKo(error));
      void queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.all(parentSessionId) });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
  });

  const model = useMemo(() => extractWorkTaskDecisionModel(task, request), [task, request]);
  if (!model) return null;

  const disabled = !canMutate || respondMutation.isPending || respondMutation.isSuccess;
  const submit = (response: RuntimeResponse) => {
    if (disabled || responding.current) return;
    responding.current = true;
    respondMutation.mutate({
      targetSessionId: session.id,
      targetRequestId: request.id,
      response,
      guard: captureConnectionResponseGuard(),
      expectedScope: scopeKey,
    });
  };
  const blockRepeatedKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.repeat && (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
    }
  };
  const handleSingleClick = (action: () => void) => (event: MouseEvent<HTMLButtonElement>) => {
    if (event.detail > 1) return;
    action();
  };

  const badgeLabel =
    model.kind === "send"
      ? "발송 별도 승인"
      : model.kind === "send_check"
        ? "발송 확인 필요"
        : model.kind === "question"
          ? "질문"
          : "결과 확인";

  return (
    <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-3 pb-2 sm:px-6">
      <AskCardSurface
        state={respondMutation.isPending ? "sending" : errorText ? "failed" : "waiting"}
        data-testid={`pm-task-decision-${task.id}`}
      >
        <AskCardHeader className="justify-between">
          <h2 className="min-w-0 flex-1 break-words text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
            {model.title}
          </h2>
          <span className="inline-flex shrink-0 items-center rounded-[var(--r-pill)] border border-[var(--needs,var(--status-waiting))]/40 bg-[var(--needs,var(--status-waiting))]/10 px-2 py-0.5 text-[length:var(--t-3xs)] font-medium text-[var(--needs,var(--status-waiting))]">
            {badgeLabel}
          </span>
        </AskCardHeader>

        <div className="space-y-3 p-3.5 text-[length:var(--t-ui)]">
          {model.kind === "send" || model.kind === "send_check" ? (
            <>
              <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1.5 text-[length:var(--t-2xs)]">
                <dt className="text-[var(--fg3)]">보내는 계정</dt>
                <dd className="min-w-0 break-words text-[var(--fg)]">
                  {model.send.accountLabel}
                  {model.send.kind ? ` (${model.send.kind})` : ""}
                </dd>
                <dt className="text-[var(--fg3)]">받는 곳</dt>
                <dd className="min-w-0 break-words text-[var(--fg)]">
                  {model.send.recipients.length > 0
                    ? model.send.recipients.join(", ")
                    : model.send.accountLabel}
                </dd>
                {model.send.subject ? (
                  <>
                    <dt className="text-[var(--fg3)]">제목</dt>
                    <dd className="min-w-0 break-words text-[var(--fg)]">{model.send.subject}</dd>
                  </>
                ) : null}
                {model.send.threadId ? (
                  <>
                    <dt className="text-[var(--fg3)]">스레드</dt>
                    <dd className="min-w-0 break-words font-mono text-[var(--fg)]">
                      {model.send.threadId}
                    </dd>
                  </>
                ) : null}
              </dl>
              <div
                data-testid={`pm-send-body-${task.id}`}
                className="max-h-56 overflow-auto rounded-[var(--r-md)] bg-[var(--well,var(--sunk))] px-3 py-2 text-[length:var(--t-ui)] whitespace-pre-wrap break-words text-[var(--fg)]"
              >
                {model.send.body}
              </div>
              {model.kind === "send" ? (
                <>
                  <Input
                    value={revisionNote}
                    disabled={disabled}
                    onChange={(event) => setRevisionNote(event.target.value)}
                    placeholder="거절 시 남길 말 (선택)"
                    aria-label="거절 사유"
                    data-testid={`pm-send-note-${task.id}`}
                  />
                  <AskCardActions>
                    <Button
                      type="button"
                      size="sm"
                      disabled={disabled}
                      data-testid={`pm-send-approve-${task.id}`}
                      onKeyDown={blockRepeatedKey}
                      onClick={handleSingleClick(() =>
                        submit({ kind: "approval", decision: "allow_once" }),
                      )}
                      className="min-h-9 pointer-coarse:min-h-11"
                    >
                      발송 승인
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={disabled}
                      data-testid={`pm-send-deny-${task.id}`}
                      onKeyDown={blockRepeatedKey}
                      onClick={handleSingleClick(() => {
                        const note = revisionNote.trim();
                        submit({
                          kind: "approval",
                          decision: "deny",
                          ...(note ? { message: note } : {}),
                        });
                      })}
                      className="min-h-9 pointer-coarse:min-h-11"
                    >
                      거절
                    </Button>
                  </AskCardActions>
                </>
              ) : (
                <AskCardActions>
                  {model.options.map((opt) => (
                    <Button
                      key={opt.id}
                      type="button"
                      size="sm"
                      variant={opt.id === "sent" ? "default" : "outline"}
                      disabled={disabled}
                      data-testid={`pm-send-check-${opt.id}-${task.id}`}
                      onKeyDown={blockRepeatedKey}
                      onClick={handleSingleClick(() =>
                        submit({ kind: "answer", answers: { choice: [opt.id] } }),
                      )}
                      className="min-h-9 pointer-coarse:min-h-11"
                    >
                      {opt.title}
                    </Button>
                  ))}
                </AskCardActions>
              )}
            </>
          ) : model.kind === "result_choice" ? (
            <>
              {model.summary ? (
                <p className="break-words text-[length:var(--t-2xs)] text-[var(--fg2)]">
                  {model.summary}
                </p>
              ) : null}
              <div role="radiogroup" aria-label={model.title} className="space-y-2">
                {model.options.map((opt) => {
                  const checked = selectedChoice === opt.id;
                  return (
                    <label
                      key={opt.id}
                      data-selected={checked ? "true" : "false"}
                      className={cn(
                        "flex cursor-pointer flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line)] p-2.5 transition-colors",
                        checked ? "bg-[var(--sel)]" : "bg-[var(--paper)] hover:bg-[var(--hov)]",
                      )}
                    >
                      <span className="flex items-center gap-2 font-medium text-[var(--fg)]">
                        <input
                          type="radio"
                          name={`work-choice-${task.id}`}
                          value={opt.id}
                          checked={checked}
                          disabled={disabled}
                          onChange={() => setSelectedChoice(opt.id)}
                        />
                        <span className="min-w-0 break-words">{opt.title}</span>
                      </span>
                      <SafeWorkContentPreview format={opt.format} content={opt.content} />
                    </label>
                  );
                })}
              </div>
              <Input
                value={revisionNote}
                disabled={disabled}
                onChange={(event) => setRevisionNote(event.target.value)}
                placeholder="수정 요청 시 고칠 점을 적어 주세요"
                aria-label="수정 요청 내용"
                data-testid={`pm-choice-feedback-${task.id}`}
              />
              <AskCardActions>
                <Button
                  type="button"
                  size="sm"
                  disabled={disabled || !selectedChoice}
                  data-testid={`pm-choice-approve-${task.id}`}
                  onClick={() => submit({ kind: "answer", answers: { choice: [selectedChoice] } })}
                  className="min-h-9 pointer-coarse:min-h-11"
                >
                  선택 승인
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={disabled || !revisionNote.trim()}
                  data-testid={`pm-choice-revise-${task.id}`}
                  onClick={() =>
                    submit({ kind: "answer", answers: { feedback: [revisionNote.trim()] } })
                  }
                  className="min-h-9 pointer-coarse:min-h-11"
                >
                  수정 요청
                </Button>
              </AskCardActions>
            </>
          ) : model.kind === "result_approval" ? (
            <>
              {model.summary ? (
                <p className="break-words text-[length:var(--t-2xs)] text-[var(--fg2)]">
                  {model.summary}
                </p>
              ) : null}
              <SafeWorkContentPreview format={model.format} content={model.content} />
              <Input
                value={revisionNote}
                disabled={disabled}
                onChange={(event) => setRevisionNote(event.target.value)}
                placeholder="수정 요청 시 남길 말 (선택)"
                aria-label="수정 요청 내용"
                data-testid={`pm-result-feedback-${task.id}`}
              />
              <AskCardActions>
                <Button
                  type="button"
                  size="sm"
                  disabled={disabled}
                  data-testid={`pm-result-approve-${task.id}`}
                  onClick={() => submit({ kind: "approval", decision: "allow_once" })}
                  className="min-h-9 pointer-coarse:min-h-11"
                >
                  승인
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={disabled}
                  data-testid={`pm-result-revise-${task.id}`}
                  onClick={() => {
                    const note = revisionNote.trim();
                    submit({
                      kind: "approval",
                      decision: "deny",
                      ...(note ? { message: note } : {}),
                    });
                  }}
                  className="min-h-9 pointer-coarse:min-h-11"
                >
                  수정 요청
                </Button>
              </AskCardActions>
            </>
          ) : (
            <>
              {model.context ? (
                <p className="break-words text-[length:var(--t-2xs)] text-[var(--fg2)]">
                  {model.context}
                </p>
              ) : null}
              {model.options.length > 0 ? (
                <div role="radiogroup" aria-label={model.title} className="flex flex-wrap gap-1.5">
                  {model.options.map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      disabled={disabled}
                      aria-pressed={selectedChoice === opt.id && !answerText.trim()}
                      onClick={() => {
                        setSelectedChoice(opt.id);
                        setAnswerText("");
                      }}
                      className={cn(
                        "nara-focus-inset min-h-8 rounded-[var(--r-md)] border border-[var(--line)] px-3 text-[length:var(--t-2xs)] font-medium pointer-coarse:min-h-11",
                        selectedChoice === opt.id && !answerText.trim()
                          ? "bg-[var(--sel)] text-[var(--fg)]"
                          : "bg-[var(--paper)] text-[var(--fg2)] hover:bg-[var(--hov)]",
                      )}
                    >
                      {opt.title}
                    </button>
                  ))}
                </div>
              ) : null}
              <Input
                value={answerText}
                disabled={disabled}
                onChange={(event) => setAnswerText(event.target.value)}
                placeholder="답변을 입력해 주세요"
                aria-label="질문 답변"
                data-testid={`pm-question-input-${task.id}`}
              />
              <AskCardActions>
                <Button
                  type="button"
                  size="sm"
                  disabled={disabled || !(answerText.trim() || selectedChoice)}
                  data-testid={`pm-question-submit-${task.id}`}
                  onClick={() => {
                    const value = answerText.trim() || selectedChoice;
                    if (!value) return;
                    submit({ kind: "answer", answers: { answer: [value] } });
                  }}
                  className="min-h-9 pointer-coarse:min-h-11"
                >
                  답변 보내기
                </Button>
              </AskCardActions>
            </>
          )}

          {blockMessage ? (
            <p
              role="status"
              data-testid={`pm-task-decision-blocked-${task.id}`}
              className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {blockMessage}
            </p>
          ) : null}

          {errorText ? (
            <p
              role="alert"
              data-testid={`pm-task-decision-error-${task.id}`}
              className="text-[length:var(--t-2xs)] text-[var(--failed)]"
            >
              {errorText}
            </p>
          ) : null}
        </div>
      </AskCardSurface>
    </div>
  );
}

export function WorkTaskSessionDock({
  session,
  state,
}: {
  session: Session;
  state: WorkTaskSessionState;
}) {
  const parentSessionId = state.parentSessionId;
  const task = state.access?.verifiedTask ?? null;
  const socket = useConnectionStore((store) => store.socket);
  const offline = useClientDisconnected();

  const detailQuery = useQuery({
    queryKey: pmWorkTasksKeys.detail(parentSessionId ?? "", task?.id ?? ""),
    queryFn: ({ signal }) => fetchPmWorkTaskDetail(parentSessionId ?? "", task?.id ?? "", signal),
    enabled: Boolean(parentSessionId && task),
    retry: false,
  });

  if (!state.isWorkTask || !state.access) return null;

  const verifiedRequest =
    task &&
    task.request &&
    detailQuery.data &&
    detailQuery.data.task.id === task.id &&
    detailQuery.data.task.sessionId === session.id &&
    detailQuery.data.request?.id === task.request.id
      ? detailQuery.data.request
      : null;

  const verifiedResult =
    task &&
    task.status === "done" &&
    !task.request &&
    detailQuery.data &&
    detailQuery.data.task.id === task.id &&
    detailQuery.data.task.sessionId === session.id
      ? detailQuery.data.result
      : null;

  const evidenceTask =
    task &&
    detailQuery.data?.task.id === task.id &&
    detailQuery.data.task.batchId === task.batchId &&
    detailQuery.data.task.attempt === task.attempt &&
    detailQuery.data.task.sessionId === session.id
      ? detailQuery.data.task
      : null;

  const evidenceTarget = evidenceTask ?? (detailQuery.isError && task ? task : null);

  return (
    <>
      {evidenceTarget ? (
        <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] space-y-2 px-3 pb-2 sm:px-6">
          {detailQuery.isError && !task?.request ? (
            <QueryErrorAlert
              testId={`pm-result-detail-error-${evidenceTarget.id}`}
              title={workTaskReadErrorMessageKo(detailQuery.error)}
              hint="최신 기록을 확인하지 못했어요."
              retryLabel="다시 불러오기"
              retrying={detailQuery.isFetching}
              onRetry={() => void detailQuery.refetch()}
            />
          ) : null}
          <details
            data-testid={`pm-result-detail-${evidenceTarget.id}`}
            className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] px-2.5"
          >
            <summary className="nara-focus-inset flex min-h-8 cursor-pointer items-center rounded-[var(--r-sm)] text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] pointer-coarse:min-h-11">
              결과 근거 보기
            </summary>
            <div className="max-h-64 overflow-y-auto pb-2.5">
              <WorkTaskEvidenceCard
                task={evidenceTarget}
                result={evidenceTask ? (detailQuery.data?.result ?? null) : null}
                scopeMatches={Boolean(evidenceTask)}
                connectionStale={
                  offline || socket !== "open" || detailQuery.isFetching || detailQuery.isError
                }
                readError={detailQuery.isError}
              />
            </div>
          </details>
        </div>
      ) : null}

      {task && parentSessionId && task.request ? (
        verifiedRequest ? (
          <WorkTaskRequestPanel
            key={verifiedRequest.id}
            session={session}
            parentSessionId={parentSessionId}
            task={task}
            request={verifiedRequest}
            canMutate={state.access.canMutate}
            blockMessage={state.access.inlineBlockMessage}
          />
        ) : detailQuery.isError ? (
          <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-3 pb-2 sm:px-6">
            <QueryErrorAlert
              testId={`pm-task-decision-error-${task.id}`}
              title={workTaskReadErrorMessageKo(detailQuery.error)}
              hint="요청 원문을 확인해야 승인하거나 답할 수 있어요."
              retryLabel="요청 다시 불러오기"
              retrying={detailQuery.isFetching}
              onRetry={() => void detailQuery.refetch()}
            />
          </div>
        ) : (
          <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-3 pb-2 sm:px-6">
            <NaraNote
              testId={`pm-task-decision-loading-${task.id}`}
              title={task.request.title}
              reason="요청 내용을 불러오는 중이에요…"
            />
          </div>
        )
      ) : null}

      {verifiedResult ? (
        <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-3 pb-2 sm:px-6">
          <NaraNote
            testId={`pm-task-result-${task?.id ?? session.id}`}
            title={
              verifiedResult.choice
                ? `확정: ${verifiedResult.choice.title}`
                : `확정: ${verifiedResult.title}`
            }
            reason={formatRequestContentSummary(verifiedResult.content) ?? undefined}
          />
        </div>
      ) : null}

      {parentSessionId ? (
        <PmWorkTasksMobileTrigger sessionId={parentSessionId} activeTaskSessionId={session.id} />
      ) : null}
    </>
  );
}
