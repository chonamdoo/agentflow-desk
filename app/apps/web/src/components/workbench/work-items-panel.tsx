import type { ItemOf } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  History,
  ListChecks,
  Lock,
  Plus,
  RefreshCw,
  RotateCcw,
  XCircle,
} from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { create } from "zustand";
import { isTodoListActive, TodoRow } from "@/components/thread/cards/simple-cards";
import { Button, Card, Chip, type DsStatusTone, Input } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { t as translateCurrent, useI18n } from "@/lib/i18n";
import { isClientDisconnected, offlineActionErrorMessage } from "@/lib/offline-guard";
import { useProjectArchived, useSession, useSnapshotData } from "@/lib/queries";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { subscribeBotConversationAuthAndScope } from "@/stores/bot-conversation-scope";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import {
  createSessionWorkItem,
  createWorkItemIdempotencyKey,
  formatWorkItemError,
  listSessionWorkItemHistory,
  listSessionWorkItems,
  type SessionWorkItem,
  type SessionWorkItemStatus,
  type SessionWorkItemsListResponse,
  sessionWorkItemsHistoryKey,
  sessionWorkItemsKey,
  transitionSessionWorkItem,
  WorkItemApiError,
} from "./work-items-api";

function mergeMonotonicWorkItems(
  prev: SessionWorkItemsListResponse | undefined,
  incoming: SessionWorkItemsListResponse,
): { data: SessionWorkItemsListResponse; staleDetected: boolean } {
  if (!prev || prev.sessionId !== incoming.sessionId) {
    return { data: incoming, staleDetected: false };
  }
  const incomingById = new Map(incoming.workItems.map((item) => [item.id, item]));
  for (const existing of prev.workItems) {
    const nextItem = incomingById.get(existing.id);
    if (!nextItem || nextItem.revision < existing.revision) {
      return { data: prev, staleDetected: true };
    }
  }
  return { data: incoming, staleDetected: false };
}

function statusTone(status: SessionWorkItemStatus): DsStatusTone {
  switch (status) {
    case "in_progress":
      return "running";
    case "blocked":
      return "failed";
    case "verified_done":
      return "done";
    case "dropped_by_user":
      return "refusal";
    default:
      return "idle";
  }
}

function statusLabel(status: SessionWorkItemStatus, isKo: boolean): string {
  switch (status) {
    case "open":
      return translateCurrent("status.issue.open");
    case "in_progress":
      return isKo ? "진행 중" : "In progress";
    case "blocked":
      return isKo ? "차단됨" : "Blocked";
    case "verified_done":
      return isKo ? "검증 완료" : "Verified done";
    case "dropped_by_user":
      return isKo ? "사용자 철회" : "Dropped by user";
  }
}

function isTerminalStatus(status: SessionWorkItemStatus): boolean {
  return status === "verified_done" || status === "dropped_by_user";
}

type RootTodoState =
  | { readonly kind: "none" }
  | { readonly kind: "cleared"; readonly item: ItemOf<"todo_list"> }
  | { readonly kind: "active"; readonly item: ItemOf<"todo_list">; readonly active: boolean };

function latestRootTodoState(transcript: TranscriptState | undefined): RootTodoState {
  if (!transcript?.rootThreadId) return { kind: "none" };
  const rootThread = transcript.threads[transcript.rootThreadId];
  if (!rootThread || rootThread.parentThreadId !== null) return { kind: "none" };
  for (let i = rootThread.itemIds.length - 1; i >= 0; i--) {
    const id = rootThread.itemIds[i];
    if (!id) continue;
    const entry = transcript.items[id];
    if (!entry || entry.threadId !== transcript.rootThreadId || entry.item.kind !== "todo_list") {
      continue;
    }
    if (entry.item.todos.length === 0) {
      return entry.item.status === "completed"
        ? { kind: "cleared", item: entry.item }
        : { kind: "none" };
    }
    return {
      kind: "active",
      item: entry.item,
      active: isTodoListActive(entry.item, transcript),
    };
  }
  return { kind: "none" };
}

interface WorkItemDraft {
  title: string;
  constraint: string;
  pendingCreate?: { fingerprint: string; key: string } | undefined;
}

const emptyWorkItemDraft: WorkItemDraft = { title: "", constraint: "" };

const useWorkItemDraftStore = create<{
  drafts: Record<string, WorkItemDraft>;
  setDraft: (sessionId: string, patch: Partial<WorkItemDraft>) => void;
  clearDraft: (sessionId: string) => void;
  clearAll: () => void;
}>()((set) => ({
  drafts: {},
  setDraft: (sessionId, patch) =>
    set((state) => ({
      drafts: {
        ...state.drafts,
        [sessionId]: { ...(state.drafts[sessionId] ?? emptyWorkItemDraft), ...patch },
      },
    })),
  clearDraft: (sessionId) =>
    set((state) => {
      if (!(sessionId in state.drafts)) return state;
      const { [sessionId]: _removed, ...next } = state.drafts;
      return { drafts: next };
    }),
  clearAll: () => set((state) => (Object.keys(state.drafts).length === 0 ? state : { drafts: {} })),
}));

subscribeBotConversationAuthAndScope({
  keepAcrossServerRestart: true,
  purgeAll: () => useWorkItemDraftStore.getState().clearAll(),
});

export function WorkItemsPanel({ sessionId }: { sessionId: string }) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const client = useClient();
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const capabilities = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session?.provider)?.capabilities,
    undefined,
  );
  const noLiveTodos = capabilities?.liveTodoStream === false;
  const noLiveSubagents = capabilities?.liveSubagentStream === false;
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const archived = useProjectArchived(session?.projectId) || Boolean(session?.archivedAt);
  const transcript = useTranscriptsStore((s) => (sessionId ? s.byId[sessionId] : undefined));
  const aiTodoState = useMemo(() => latestRootTodoState(transcript), [transcript]);
  const aiTodo = aiTodoState.kind === "active" ? aiTodoState : null;

  const draft = useWorkItemDraftStore((s) => s.drafts[sessionId] ?? emptyWorkItemDraft);
  const title = draft.title;
  const constraint = draft.constraint;
  const [view, setView] = useState<"list" | "history">("list");
  const [evidenceDrafts, setEvidenceDrafts] = useState<Record<string, string>>({});
  const [readOnlyDenied, setReadOnlyDenied] = useState(false);
  const [errorBanner, setErrorBanner] = useState<{ code: string; message: string } | null>(null);
  const activeSessionRef = useRef(sessionId);
  activeSessionRef.current = sessionId;
  const createInFlightRef = useRef(false);
  const transitionInFlightRef = useRef(false);

  const isReadOnly = archived || viewOnly || readOnlyDenied;

  const listQuery = useQuery({
    queryKey: sessionWorkItemsKey(sessionId),
    queryFn: () => listSessionWorkItems(sessionId),
    enabled: Boolean(sessionId && client.kind === "http"),
    retry: false,
  });

  const historyQuery = useQuery({
    queryKey: sessionWorkItemsHistoryKey(sessionId),
    queryFn: () => listSessionWorkItemHistory(sessionId),
    enabled: Boolean(sessionId && client.kind === "http" && view === "history"),
    retry: false,
  });

  const handleMutationError = (err: unknown, targetSessionId: string) => {
    if (err instanceof WorkItemApiError && err.status === 409) {
      void queryClient.invalidateQueries({ queryKey: sessionWorkItemsKey(targetSessionId) });
      void queryClient.invalidateQueries({ queryKey: sessionWorkItemsHistoryKey(targetSessionId) });
    }
    if (activeSessionRef.current !== targetSessionId) return;
    const formatted = formatWorkItemError(err, isKo);
    if (err instanceof WorkItemApiError && err.status === 403) {
      setReadOnlyDenied(true);
    }
    setErrorBanner({ code: formatted.code, message: formatted.message });
  };

  const createMutation = useMutation({
    networkMode: "always",
    mutationFn: (vars: {
      targetSessionId: string;
      title: string;
      verbatimConstraint?: string;
      idempotencyKey: string;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(new WorkItemApiError(0, "offline", offlineActionErrorMessage(lang)));
      }
      return createSessionWorkItem(vars.targetSessionId, {
        title: vars.title,
        ...(vars.verbatimConstraint ? { verbatimConstraint: vars.verbatimConstraint } : {}),
        idempotencyKey: vars.idempotencyKey,
      });
    },
    onSuccess: (res, vars) => {
      const targetKey = sessionWorkItemsKey(res.sessionId);
      const nextPayload: SessionWorkItemsListResponse = {
        sessionId: res.sessionId,
        workItems: res.workItems,
        completionAuthority: res.completionAuthority,
        isRunDoneTruth: res.isRunDoneTruth,
      };
      let shouldResync = activeSessionRef.current !== vars.targetSessionId;
      queryClient.setQueryData<SessionWorkItemsListResponse>(targetKey, (prev) => {
        const merged = mergeMonotonicWorkItems(prev, nextPayload);
        if (merged.staleDetected) shouldResync = true;
        return merged.data;
      });
      if (shouldResync) {
        void queryClient.invalidateQueries({ queryKey: targetKey });
      }
      void queryClient.invalidateQueries({
        queryKey: sessionWorkItemsHistoryKey(res.sessionId),
      });
      const { drafts, setDraft, clearDraft } = useWorkItemDraftStore.getState();
      const current = drafts[vars.targetSessionId];
      if (current?.pendingCreate?.key === vars.idempotencyKey) {
        setDraft(vars.targetSessionId, { pendingCreate: undefined });
      }
      if (
        current &&
        current.title.trim() === vars.title &&
        current.constraint.trim() === (vars.verbatimConstraint ?? "")
      ) {
        clearDraft(vars.targetSessionId);
      }
      if (activeSessionRef.current !== vars.targetSessionId) return;
      setErrorBanner(null);
    },
    onError: (err, vars) => handleMutationError(err, vars.targetSessionId),
    onSettled: () => {
      createInFlightRef.current = false;
    },
  });

  const transitionMutation = useMutation({
    networkMode: "always",
    mutationFn: (vars: {
      targetSessionId: string;
      item: SessionWorkItem;
      status: SessionWorkItemStatus;
      evidenceRef?: string;
      allowReopen?: boolean;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(new WorkItemApiError(0, "offline", offlineActionErrorMessage(lang)));
      }
      const trimmedEvidence = vars.evidenceRef?.trim();
      if (vars.status === "verified_done" && !trimmedEvidence) {
        return Promise.reject(
          new WorkItemApiError(
            400,
            "evidence_ref_required",
            isKo
              ? "검증 완료로 전환하려면 검증 근거를 직접 입력해야 합니다."
              : "Verification evidence is required before marking an item verified done.",
          ),
        );
      }
      return transitionSessionWorkItem(vars.targetSessionId, vars.item.id, {
        status: vars.status,
        expectedRevision: vars.item.revision,
        ...(trimmedEvidence ? { evidenceRef: trimmedEvidence } : {}),
        ...(vars.allowReopen ? { allowReopen: true } : {}),
      });
    },
    onSuccess: (res, vars) => {
      const targetKey = sessionWorkItemsKey(res.sessionId);
      const nextPayload: SessionWorkItemsListResponse = {
        sessionId: res.sessionId,
        workItems: res.workItems,
        completionAuthority: res.completionAuthority,
        isRunDoneTruth: res.isRunDoneTruth,
      };
      let shouldResync = activeSessionRef.current !== vars.targetSessionId;
      queryClient.setQueryData<SessionWorkItemsListResponse>(targetKey, (prev) => {
        const merged = mergeMonotonicWorkItems(prev, nextPayload);
        if (merged.staleDetected) shouldResync = true;
        return merged.data;
      });
      if (shouldResync) {
        void queryClient.invalidateQueries({ queryKey: targetKey });
      }
      void queryClient.invalidateQueries({
        queryKey: sessionWorkItemsHistoryKey(res.sessionId),
      });
      if (activeSessionRef.current !== vars.targetSessionId) return;
      setErrorBanner(null);
      setEvidenceDrafts((prev) => {
        if (!(vars.item.id in prev)) return prev;
        const next = { ...prev };
        delete next[vars.item.id];
        return next;
      });
    },
    onError: (err, vars) => handleMutationError(err, vars.targetSessionId),
    onSettled: () => {
      transitionInFlightRef.current = false;
    },
  });

  const submitTransition = (
    item: SessionWorkItem,
    status: SessionWorkItemStatus,
    evidenceRef?: string,
    allowReopen?: boolean,
  ) => {
    if (isReadOnly || transitionMutation.isPending || transitionInFlightRef.current) return;
    transitionInFlightRef.current = true;
    transitionMutation.mutate({
      targetSessionId: sessionId,
      item,
      status,
      evidenceRef,
      allowReopen,
    });
  };

  const aiDoneCount = aiTodo
    ? aiTodo.item.todos.filter((todo) => todo.status === "completed").length
    : 0;
  const aiTotalCount = aiTodo ? aiTodo.item.todos.length : 0;
  const aiProgressPct = aiTotalCount > 0 ? (aiDoneCount / aiTotalCount) * 100 : 0;
  const reopenLabel = t("workItems.reopen");

  const items = listQuery.data?.workItems ?? [];
  const openItems = items.filter((item) => !isTerminalStatus(item.status));
  const closedItems = items.filter((item) => isTerminalStatus(item.status));

  return (
    <div
      data-part="view"
      data-view-kind="table"
      data-testid="session-work-items-panel"
      className="flex h-full min-h-0 flex-col bg-[var(--s1,var(--panel))] text-[var(--fg,var(--foreground))]"
    >
      <div className="flex shrink-0 items-center justify-between gap-[var(--s2u)] border-b border-[var(--line,var(--border))] px-[var(--s3u)] py-[var(--s2u)]">
        <div className="flex min-w-0 flex-wrap items-center gap-[var(--s1u)]">
          <Button
            type="button"
            variant={view === "list" ? "secondary" : "ghost"}
            size="xs"
            className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
            data-testid="work-items-tab-list"
            onClick={() => setView("list")}
          >
            <ListChecks className="size-3.5" />
            {isKo ? `목록 (${items.length})` : `Items (${items.length})`}
          </Button>
          <Button
            type="button"
            variant={view === "history" ? "secondary" : "ghost"}
            size="xs"
            className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
            data-testid="work-items-tab-history"
            onClick={() => setView("history")}
          >
            <History className="size-3.5" />
            {isKo ? "종결 · 변경 이력" : "History"}
          </Button>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="xs"
          className="pointer-coarse:min-h-11 pointer-coarse:min-w-11"
          data-testid="work-items-refresh-btn"
          aria-label={isKo ? "새로고침" : "Refresh"}
          onClick={() => {
            void queryClient.invalidateQueries({ queryKey: sessionWorkItemsKey(sessionId) });
            void queryClient.invalidateQueries({ queryKey: sessionWorkItemsHistoryKey(sessionId) });
          }}
        >
          <RefreshCw className="size-3.5" />
        </Button>
      </div>

      <div
        data-panel-scroll="work-items"
        className="min-h-0 flex-1 space-y-[var(--s3u)] overflow-y-auto px-[var(--s3u)] py-[var(--s3u)] scroll-thin"
      >
        {(noLiveTodos || noLiveSubagents) && (
          <p
            data-testid="work-items-live-unsupported"
            className="break-words text-xs text-[var(--fg3,var(--muted-foreground))]"
          >
            {t(
              noLiveTodos && noLiveSubagents
                ? "workItems.noLiveBoth"
                : noLiveTodos
                  ? "workItems.noLiveTodos"
                  : "workItems.noLiveSubagents",
            )}
          </p>
        )}
        <div
          data-testid="work-items-authority-notice"
          className="break-words rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))]/60 px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg3,var(--muted-foreground))]"
        >
          <div className="font-medium text-[var(--fg2,var(--foreground))]">
            {isKo ? "세션 작업 기록 (복구 보조 원장)" : "Session work ledger (recovery aid)"}
          </div>
          <p className="mt-[var(--s1u)] leading-relaxed">
            {isKo
              ? "실제 완료 진실원천(run.done) · 보고 TodoWrite · 봇 B2 체크리스트와 분리된 세션 보조 목록입니다."
              : "Strictly separate from run.done completion truth, report TodoWrite, and bot B2 checklists."}
          </p>
          {listQuery.data && (
            <div className="mt-[var(--s1u)] flex flex-wrap gap-[var(--s1u)] font-mono text-2xs">
              <Chip tone="idle">isRunDoneTruth: false</Chip>
              <Chip tone="idle">{listQuery.data.completionAuthority}</Chip>
            </div>
          )}
        </div>

        {isReadOnly && (
          <div
            role="status"
            data-testid="work-items-readonly-banner"
            className="flex items-center gap-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg2,var(--foreground))]"
          >
            <Lock className="size-3.5 shrink-0" />
            <span className="min-w-0 wrap-anywhere">
              {isKo
                ? "읽기 전용 모드입니다. 목록과 종결 이력 조회만 가능합니다."
                : "Read-only mode. Viewing items and history only."}
            </span>
          </div>
        )}

        {errorBanner && (
          <div
            role="alert"
            data-testid="work-items-error"
            className="rounded-[var(--r-md)] border border-destructive/40 bg-destructive/10 px-[var(--s3u)] py-[var(--s2u)] text-xs text-destructive"
          >
            <div className="flex items-start justify-between gap-[var(--s2u)]">
              <span
                data-testid="work-items-error-code"
                className="min-w-0 break-all font-mono font-medium"
              >
                {errorBanner.code}
              </span>
              <Button
                type="button"
                variant="ghost"
                size="xs"
                className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
                onClick={() => setErrorBanner(null)}
              >
                {isKo ? "닫기" : "Dismiss"}
              </Button>
            </div>
            <p className="mt-[var(--s1u)] wrap-anywhere">{errorBanner.message}</p>
          </div>
        )}

        {view === "list" ? (
          <>
            {aiTodoState.kind === "cleared" && (
              <div
                data-testid="work-items-ai-todos-cleared"
                data-plan-state="cleared"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))]/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg3,var(--muted-foreground))]"
              >
                {t("workItems.aiTodos.cleared")}
              </div>
            )}

            {aiTodo && (
              <Card
                data-testid="work-items-ai-todos"
                className="space-y-[var(--s2u)] p-[var(--s3u)]"
              >
                <div className="flex min-w-0 flex-wrap items-center justify-between gap-[var(--s2u)]">
                  <span className="min-w-0 wrap-anywhere text-xs font-medium text-[var(--fg2,var(--foreground))]">
                    {t("workItems.aiTodos.title", { done: aiDoneCount, total: aiTotalCount })}
                  </span>
                </div>
                <div className="h-1 overflow-hidden rounded-full bg-[var(--s3,var(--muted))]">
                  <div
                    className="h-full rounded-full bg-[var(--done,var(--status-done))] transition-[width] duration-500"
                    style={{ width: `${aiProgressPct}%` }}
                  />
                </div>
                <ul className="space-y-[var(--s1u)]">
                  {aiTodo.item.todos.map((todo, i) => (
                    <TodoRow key={todo.id ?? i} todo={todo} active={aiTodo.active} />
                  ))}
                </ul>
              </Card>
            )}

            <div className="space-y-[var(--s3u)]">
              <div className="text-xs font-medium text-[var(--fg2,var(--foreground))]">
                {t("workItems.myTodos.title")}
              </div>

              <Card className="space-y-[var(--s2u)] p-[var(--s3u)]">
                <div className="text-xs font-medium text-[var(--fg2,var(--foreground))]">
                  {isKo ? "할 일 추가" : "Add to-do"}
                </div>
                <form
                  className="space-y-[var(--s2u)]"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const trimmedTitle = title.trim();
                    if (
                      !trimmedTitle ||
                      isReadOnly ||
                      createMutation.isPending ||
                      createInFlightRef.current
                    ) {
                      return;
                    }
                    const trimmedConstraint = constraint.trim();
                    const fingerprint = JSON.stringify([
                      sessionId,
                      trimmedTitle,
                      trimmedConstraint,
                    ]);
                    const idempotencyKey =
                      draft.pendingCreate?.fingerprint === fingerprint
                        ? draft.pendingCreate.key
                        : createWorkItemIdempotencyKey();
                    useWorkItemDraftStore.getState().setDraft(sessionId, {
                      pendingCreate: { fingerprint, key: idempotencyKey },
                    });
                    createInFlightRef.current = true;
                    createMutation.mutate({
                      targetSessionId: sessionId,
                      title: trimmedTitle,
                      ...(trimmedConstraint ? { verbatimConstraint: trimmedConstraint } : {}),
                      idempotencyKey,
                    });
                  }}
                >
                  <Input
                    data-testid="work-item-title-input"
                    value={title}
                    disabled={isReadOnly || createMutation.isPending}
                    onChange={(e) =>
                      useWorkItemDraftStore
                        .getState()
                        .setDraft(sessionId, { title: e.target.value })
                    }
                    placeholder={isKo ? "할 일 제목 입력" : "Enter to-do title"}
                    aria-label={isKo ? "할 일 제목" : "To-do title"}
                  />
                  <Input
                    data-testid="work-item-constraint-input"
                    value={constraint}
                    disabled={isReadOnly || createMutation.isPending}
                    onChange={(e) =>
                      useWorkItemDraftStore
                        .getState()
                        .setDraft(sessionId, { constraint: e.target.value })
                    }
                    placeholder={isKo ? "제약 조건 (선택)" : "Verbatim constraint (optional)"}
                    aria-label={isKo ? "할 일 제약 조건" : "To-do constraint"}
                  />
                  <Button
                    type="submit"
                    size="sm"
                    className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
                    data-testid="work-item-create-btn"
                    disabled={isReadOnly || !title.trim() || createMutation.isPending}
                  >
                    <Plus className="size-3.5" />
                    {isKo ? "항목 저장" : "Save item"}
                  </Button>
                </form>
              </Card>

              {listQuery.isLoading ? (
                <div className="py-[var(--s4u)] text-center text-xs text-[var(--fg3,var(--muted-foreground))]">
                  {t("workItems.loadingItems")}
                </div>
              ) : listQuery.error ? (
                <div className="wrap-anywhere py-[var(--s4u)] text-center text-xs text-destructive">
                  {formatWorkItemError(listQuery.error, isKo).message}
                </div>
              ) : items.length === 0 ? (
                <div
                  data-testid="work-items-empty"
                  className="py-[var(--s4u)] text-center text-xs text-[var(--fg3,var(--muted-foreground))]"
                >
                  {isKo ? "등록된 할 일이 없어요." : "No to-dos yet."}
                </div>
              ) : (
                <div className="space-y-[var(--s3u)]">
                  {openItems.length > 0 && (
                    <div className="space-y-[var(--s2u)]">
                      <div className="text-2xs font-medium text-[var(--fg3,var(--muted-foreground))]">
                        {isKo ? `열린 항목 (${openItems.length})` : `Open (${openItems.length})`}
                      </div>
                      {openItems.map((item) => (
                        <WorkItemCard
                          key={item.id}
                          item={item}
                          isKo={isKo}
                          reopenLabel={reopenLabel}
                          isReadOnly={isReadOnly}
                          busy={transitionMutation.isPending}
                          evidenceDraft={evidenceDrafts[item.id] ?? ""}
                          onEvidenceChange={(val) =>
                            setEvidenceDrafts((prev) => ({ ...prev, [item.id]: val }))
                          }
                          onTransition={(status, evidenceRef, allowReopen) =>
                            submitTransition(item, status, evidenceRef, allowReopen)
                          }
                        />
                      ))}
                    </div>
                  )}

                  {closedItems.length > 0 && (
                    <div className="space-y-[var(--s2u)]">
                      <div className="text-2xs font-medium text-[var(--fg3,var(--muted-foreground))]">
                        {isKo
                          ? `종결 · 철회 (${closedItems.length})`
                          : `Closed (${closedItems.length})`}
                      </div>
                      {closedItems.map((item) => (
                        <WorkItemCard
                          key={item.id}
                          item={item}
                          isKo={isKo}
                          reopenLabel={reopenLabel}
                          isReadOnly={isReadOnly}
                          busy={transitionMutation.isPending}
                          evidenceDraft={evidenceDrafts[item.id] ?? ""}
                          onEvidenceChange={(val) =>
                            setEvidenceDrafts((prev) => ({ ...prev, [item.id]: val }))
                          }
                          onTransition={(status, evidenceRef, allowReopen) =>
                            submitTransition(item, status, evidenceRef, allowReopen)
                          }
                        />
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          </>
        ) : (
          <div data-testid="work-items-history-list" className="space-y-[var(--s2u)]">
            {historyQuery.isLoading ? (
              <div className="py-[var(--s4u)] text-center text-xs text-[var(--fg3,var(--muted-foreground))]">
                {t("workItems.loadingHistory")}
              </div>
            ) : historyQuery.error ? (
              <div className="wrap-anywhere py-[var(--s4u)] text-center text-xs text-destructive">
                {formatWorkItemError(historyQuery.error, isKo).message}
              </div>
            ) : (historyQuery.data?.history.length ?? 0) === 0 ? (
              <div className="py-[var(--s4u)] text-center text-xs text-[var(--fg3,var(--muted-foreground))]">
                {isKo ? "기록된 변경 이력이 없습니다." : "No history entries yet."}
              </div>
            ) : (
              historyQuery.data?.history.map((entry) => (
                <Card
                  key={entry.id}
                  data-testid={`work-item-history-${entry.id}`}
                  className="space-y-[var(--s1u)] p-[var(--s3u)] text-xs"
                >
                  <div className="flex flex-wrap items-center justify-between gap-[var(--s1u)]">
                    <span className="min-w-0 flex-1 wrap-anywhere font-medium text-[var(--fg,var(--foreground))]">
                      {entry.title}
                    </span>
                    <Chip tone="idle">rev {entry.revision}</Chip>
                  </div>
                  <div className="flex flex-wrap items-center gap-[var(--s1u)] font-mono text-2xs text-[var(--fg3,var(--muted-foreground))]">
                    <span>{entry.action}</span>
                    <span>·</span>
                    <span>
                      {entry.fromStatus ? `${entry.fromStatus} → ` : ""}
                      {entry.toStatus}
                    </span>
                    <span>·</span>
                    <span className="break-all">{entry.actor}</span>
                  </div>
                  {entry.evidenceRef && (
                    <div className="break-all font-mono text-2xs text-[var(--fg2,var(--foreground))]">
                      {entry.evidenceRef}
                    </div>
                  )}
                  <div className="text-2xs text-[var(--fg3,var(--muted-foreground))]">
                    {ago(entry.createdAt, lang)}
                  </div>
                </Card>
              ))
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function WorkItemCard({
  item,
  isKo,
  reopenLabel,
  isReadOnly,
  busy,
  evidenceDraft,
  onEvidenceChange,
  onTransition,
}: {
  item: SessionWorkItem;
  isKo: boolean;
  reopenLabel: string;
  isReadOnly: boolean;
  busy: boolean;
  evidenceDraft: string;
  onEvidenceChange: (val: string) => void;
  onTransition: (
    status: SessionWorkItemStatus,
    evidenceRef?: string,
    allowReopen?: boolean,
  ) => void;
}) {
  const closed = isTerminalStatus(item.status);
  return (
    <Card
      data-testid={`work-item-row-${item.id}`}
      data-status={item.status}
      data-revision={item.revision}
      data-pinned={item.pinned ? "true" : "false"}
      data-human-protected={item.humanProtected ? "true" : "false"}
      data-last-editor={item.lastEditor ?? ""}
      className="space-y-[var(--s2u)] p-[var(--s3u)] text-xs"
    >
      <div className="space-y-[var(--s1u)]">
        <div className="min-w-0 wrap-anywhere font-medium text-[var(--fg,var(--foreground))]">
          {item.title}
        </div>
        <div className="flex flex-wrap items-center gap-[var(--s1u)]">
          {item.pinned && (
            <Chip tone="running" data-testid={`work-item-pinned-${item.id}`}>
              {translateCurrent("workItems.meta.pinned")}
            </Chip>
          )}
          {item.humanProtected && (
            <Chip tone="needs" data-testid={`work-item-protected-${item.id}`}>
              {translateCurrent("workItems.meta.humanProtected")}
            </Chip>
          )}
          {item.lastEditor && (
            <Chip tone="idle" data-testid={`work-item-last-editor-${item.id}`}>
              {translateCurrent(`workItems.meta.lastEditor.${item.lastEditor}`)}
            </Chip>
          )}
          <Chip tone={statusTone(item.status)}>{statusLabel(item.status, isKo)}</Chip>
          <Chip tone="idle">rev {item.revision}</Chip>
        </div>
      </div>

      {(item.assignee || item.dependsOn.length > 0) && (
        <div
          data-testid={`work-item-meta-${item.id}`}
          className="flex flex-wrap items-center gap-[var(--s2u)] text-2xs text-[var(--fg3,var(--muted-foreground))]"
        >
          {item.assignee && (
            <span className="min-w-0 break-all">
              {isKo ? "담당: " : "Assignee: "}
              <span className="font-mono text-[var(--fg2,var(--foreground))]">{item.assignee}</span>
            </span>
          )}
          {item.dependsOn.length > 0 && (
            <span className="min-w-0 break-all">
              {isKo ? "선행: " : "Depends on: "}
              <span className="font-mono text-[var(--fg2,var(--foreground))]">
                {item.dependsOn.join(", ")}
              </span>
            </span>
          )}
        </div>
      )}

      {item.verbatimConstraint && (
        <div className="min-w-0 wrap-anywhere rounded-[var(--r-sm)] bg-[var(--sunk,var(--muted))]/60 px-[var(--s2u)] py-[var(--s1u)] text-2xs text-[var(--fg2,var(--foreground))]">
          {item.verbatimConstraint}
        </div>
      )}

      {item.evidenceRef && (
        <div className="break-all font-mono text-2xs text-[var(--fg3,var(--muted-foreground))]">
          {isKo ? "근거: " : "Evidence: "}
          {item.evidenceRef}
        </div>
      )}

      {closed && !isReadOnly && (
        <div className="flex flex-wrap items-center gap-[var(--s1u)] pt-[var(--s1u)]">
          <Button
            type="button"
            variant="secondary"
            size="xs"
            className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
            data-testid={`work-item-reopen-${item.id}`}
            disabled={busy}
            onClick={() => onTransition("open", undefined, true)}
          >
            <RotateCcw className="size-3.5" />
            {reopenLabel}
          </Button>
        </div>
      )}

      {!closed && !isReadOnly && (
        <div className="space-y-[var(--s2u)] pt-[var(--s1u)]">
          <Input
            data-testid={`work-item-evidence-${item.id}`}
            value={evidenceDraft}
            disabled={busy}
            onChange={(e) => onEvidenceChange(e.target.value)}
            placeholder={
              isKo ? "검증 근거 참조 (완료 시 입력)" : "Evidence ref (for verified done)"
            }
            aria-label={isKo ? `${item.title} 근거` : `${item.title} evidence`}
          />
          <div className="flex flex-wrap items-center gap-[var(--s1u)]">
            {item.status !== "in_progress" && (
              <Button
                type="button"
                variant="secondary"
                size="xs"
                className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
                data-testid={`work-item-start-${item.id}`}
                disabled={busy}
                onClick={() => onTransition("in_progress")}
              >
                {isKo ? "진행" : "Start"}
              </Button>
            )}
            {item.status !== "blocked" && (
              <Button
                type="button"
                variant="ghost"
                size="xs"
                className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
                data-testid={`work-item-block-${item.id}`}
                disabled={busy}
                onClick={() => onTransition("blocked")}
              >
                {isKo ? "차단" : "Block"}
              </Button>
            )}
            <Button
              type="button"
              variant="secondary"
              size="xs"
              className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
              data-testid={`work-item-verify-${item.id}`}
              disabled={busy || evidenceDraft.trim().length === 0}
              onClick={() => {
                const trimmed = evidenceDraft.trim();
                if (!trimmed) return;
                onTransition("verified_done", trimmed);
              }}
            >
              <CheckCircle2 className="size-3.5" />
              {isKo ? "검증 완료" : "Verify done"}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="xs"
              className="pointer-coarse:min-h-11 pointer-coarse:px-[var(--s3u)]"
              data-testid={`work-item-drop-${item.id}`}
              disabled={busy}
              onClick={() => onTransition("dropped_by_user")}
            >
              <XCircle className="size-3.5" />
              {isKo ? "철회" : "Withdraw"}
            </Button>
          </div>
        </div>
      )}
    </Card>
  );
}
