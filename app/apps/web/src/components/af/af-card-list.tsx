import type { AfCard, AfProjectState, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { GitBranch, Plus, Search, ShieldAlert, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import { Button } from "@/components/ui/button";
import {
  recordAfSnapshotCards,
  recordUiCancelAfResponse,
  recordUiCancelClick,
} from "@/lib/af-diagnostics";
import { ApiRequestError, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { findCardAttachBlocked } from "./af-attach";
import type { ExecuteAf } from "./af-card-actions";
import { AfCardRow } from "./af-card-row";
import { afPendingMessage } from "./af-feedback";
import { AfRequestBanner } from "./af-request-banner";
import {
  type AfRequestBannerRecord,
  applyAbortDeadline,
  applyAbortResponse,
  applyConnectivityChange,
  createRequestingBanner,
  DEFAULT_ABORT_REQUEST_DEADLINE_MS,
  type PinnedAbortTarget,
  pinnedTargetId,
  reconcileBannerWithBoard,
} from "./af-request-banner-state";
import { resolveAuthoritativeCardState } from "./af-run-truth";
import { BEST_EFFORT_NOTICE, isBestEffortGrade, isBestEffortStdout } from "./af-scope-badge";
import { AfStartDialog, type AfStartRefusalState } from "./af-start-dialog";
import {
  collectTaskStateOptions,
  escapeAttrValue,
  formatTaskStateLabel,
  isImeComposingEvent,
  matchesAfCardFilter,
  type TaskDetailTrigger,
  useAfTaskNavStore,
} from "./af-task-navigation";
import { explainStartRefusal } from "./af-workflow-codec";
import { AfWorkflowDialog } from "./af-workflow-dialog";

export { CardStateGlyph, cardStateBadgeClass } from "./af-card-row";

const POST_OP_SYNC_DELAY_MS = 300;
const BOARD_LIVE_SYNC_INTERVAL_MS = 1_500;

const GC_UNSUPPORTED_MESSAGE =
  "이 AgentFlow는 run 하나의 워크트리 정리를 지원하지 않아 아무것도 지우지 않았습니다. AgentFlow와 프로젝트 kit을 afdesk/11 지원 판으로 올린 뒤 다시 눌러 주세요.";

export function AfCardList({
  projectId,
  diagnosedScope,
  selectedRunId,
  onSelectRun,
  onFilterChange,
  abortDeadlineMs = DEFAULT_ABORT_REQUEST_DEADLINE_MS,
}: {
  projectId: string;
  diagnosedScope?: AfProjectState["scope"];
  selectedRunId?: string | null;
  onSelectRun?: (runId: string | null, trigger?: TaskDetailTrigger) => void;
  onFilterChange?: () => void;
  abortDeadlineMs?: number;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const { disconnected, startLocked, mutationsLocked } = useHostControlLocks();
  const reachable = !disconnected;
  const [pending, setPending] = useState(() => new Set<string>());
  const [startCard, setStartCard] = useState<AfCard | null | undefined>(undefined);
  const [startRefusal, setStartRefusal] = useState<AfStartRefusalState | null>(null);
  const [workflowDialogOpen, setWorkflowDialogOpen] = useState(false);
  const [workflowDialogCompositionId, setWorkflowDialogCompositionId] = useState<string | null>(
    null,
  );
  const [readOnlyDenied, setReadOnlyDenied] = useState(false);
  const effectiveStartLocked = startLocked || readOnlyDenied;
  const effectiveMutationsLocked = mutationsLocked || readOnlyDenied;
  const [hasShownStartNotice, setHasShownStartNotice] = useState(false);
  const [trackedProjectId, setTrackedProjectId] = useState(projectId);
  const [requestBanners, setRequestBanners] = useState<Record<string, AfRequestBannerRecord>>({});
  const [bestEffortNotice, setBestEffortNotice] = useState<{
    seq: number;
    trigger: "start" | "cancel";
  } | null>(null);
  const [keyboardHint, setKeyboardHint] = useState<string | null>(null);
  const searchQuery = useAfTaskNavStore((s) => s.byProject[projectId]?.query ?? "");
  const stateFilter = useAfTaskNavStore((s) => s.byProject[projectId]?.stateFilter ?? "");
  const setSearchQuery = useAfTaskNavStore((s) => s.setQuery);
  const setStateFilter = useAfTaskNavStore((s) => s.setStateFilter);
  const resetNavFilters = useAfTaskNavStore((s) => s.resetFilters);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const listContainerRef = useRef<HTMLDivElement>(null);
  const isComposingRef = useRef(false);
  const attemptSeqRef = useRef(0);
  const deadlineTimersRef = useRef(
    new Map<string, { attemptId: number; timer: ReturnType<typeof setTimeout> }>(),
  );
  const postOpSyncTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const pendingAttemptRef = useRef(new Map<string, number>());
  const reachableRef = useRef(reachable);
  reachableRef.current = reachable;
  const clientKindRef = useRef(client.kind);
  clientKindRef.current = client.kind;

  const scheduleProjectionSync = () => {
    if (clientKindRef.current !== "http") return;
    if (postOpSyncTimerRef.current !== null) {
      clearTimeout(postOpSyncTimerRef.current);
    }
    postOpSyncTimerRef.current = setTimeout(() => {
      postOpSyncTimerRef.current = null;
      if (!reachableRef.current) return;
      if (queryClient.isFetching({ queryKey: snapshotKey }) > 0) return;
      void queryClient.refetchQueries({ queryKey: snapshotKey }, { cancelRefetch: false });
    }, POST_OP_SYNC_DELAY_MS);
  };

  if (trackedProjectId !== projectId) {
    setTrackedProjectId(projectId);
    setStartCard(undefined);
    setStartRefusal(null);
    setWorkflowDialogOpen(false);
    setWorkflowDialogCompositionId(null);
    setHasShownStartNotice(false);
    setBestEffortNotice(null);
    setKeyboardHint(null);
    setRequestBanners({});
  }

  useEffect(() => {
    const timers = deadlineTimersRef.current;
    let disposed = false;
    let pollTimer: ReturnType<typeof setTimeout> | null = null;
    const scheduleNextPoll = () => {
      if (disposed) return;
      pollTimer = setTimeout(() => {
        pollTimer = null;
        if (disposed) return;
        if (
          clientKindRef.current !== "http" ||
          !reachableRef.current ||
          (typeof document !== "undefined" && document.visibilityState === "hidden") ||
          queryClient.isFetching({ queryKey: snapshotKey }) > 0
        ) {
          scheduleNextPoll();
          return;
        }
        void queryClient
          .refetchQueries({ queryKey: snapshotKey }, { cancelRefetch: false })
          .finally(() => {
            scheduleNextPoll();
          });
      }, BOARD_LIVE_SYNC_INTERVAL_MS);
    };
    scheduleNextPoll();
    return () => {
      disposed = true;
      if (pollTimer !== null) {
        clearTimeout(pollTimer);
        pollTimer = null;
      }
      for (const entry of timers.values()) {
        clearTimeout(entry.timer);
      }
      timers.clear();
      if (postOpSyncTimerRef.current !== null) {
        clearTimeout(postOpSyncTimerRef.current);
        postOpSyncTimerRef.current = null;
      }
    };
  }, [queryClient]);

  const project = afState?.projects.find((p) => p.id === projectId);
  const cards = project?.cards ?? afState?.cards.filter((card) => card.project === projectId) ?? [];
  const runs = project?.runs ?? afState?.runs.filter((run) => run.project === projectId) ?? [];
  const runMap = new Map(runs.map((run) => [run.run, run]));
  const prMap = new Map((project?.prs ?? []).map((pr) => [pr.run, pr]));
  const capacity = project?.capacity ?? null;
  const empty = cards.length === 0 && runs.length === 0;
  const hasActiveFilter = Boolean(searchQuery.trim() || stateFilter);
  const activeCards: AfCard[] = [];
  const filteredCards: AfCard[] = [];
  const states = new Set<string>();
  if (stateFilter) states.add(stateFilter);
  let queuedCount = 0;
  for (const card of cards) {
    const { displayState } = resolveAuthoritativeCardState(
      card,
      card.run ? runMap.get(card.run) : undefined,
    );
    const state = displayState.toUpperCase();
    states.add(state);
    if (state === "QUEUED") queuedCount++;
    const displayCard =
      displayState === card.card_state ? card : { ...card, card_state: displayState };
    if (["WORKING", "QUEUED", "NEEDS_YOU", "IDLE", "PAUSED"].includes(state)) {
      activeCards.push(displayCard);
    }
    if (
      !hasActiveFilter ||
      matchesAfCardFilter(
        displayCard,
        card.run ? prMap.get(card.run) : undefined,
        searchQuery,
        stateFilter,
      )
    ) {
      filteredCards.push(card);
    }
  }
  const stateOptions = collectTaskStateOptions(states);

  const searchInputRefCallback = useCallback((node: HTMLInputElement | null) => {
    searchInputRef.current = node;
    if (!node) return;
    const handleSlashShortcut = (event: KeyboardEvent) => {
      if (
        event.key !== "/" ||
        event.altKey ||
        event.ctrlKey ||
        event.metaKey ||
        isImeComposingEvent(event)
      ) {
        return;
      }
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }
      if (document.querySelector('[role="dialog"][data-state="open"], dialog[open]')) {
        return;
      }
      event.preventDefault();
      node.focus();
      node.select();
    };
    document.addEventListener("keydown", handleSlashShortcut);
    return () => {
      document.removeEventListener("keydown", handleSlashShortcut);
      if (searchInputRef.current === node) {
        searchInputRef.current = null;
      }
    };
  }, []);

  const focusRowTriggerAt = (index: number) => {
    const container = listContainerRef.current;
    if (!container) return false;
    const rows = container.querySelectorAll<HTMLElement>("[data-af-card-row]");
    const targetRow = rows[index];
    if (!targetRow) return false;
    const trigger =
      targetRow.querySelector<HTMLElement>('[data-af-nav-control="title"]') ??
      targetRow.querySelector<HTMLElement>('[data-af-nav-control="run"]');
    if (trigger) {
      trigger.focus();
      return true;
    }
    return false;
  };

  const handleQueryChange = (value: string) => {
    setSearchQuery(projectId, value);
    setKeyboardHint(null);
    onFilterChange?.();
  };

  const handleStateFilterChange = (value: string) => {
    setStateFilter(projectId, value);
    setKeyboardHint(null);
    onFilterChange?.();
  };

  const handleResetFilters = (resetAll: boolean) => {
    if (resetAll) {
      resetNavFilters(projectId);
    } else {
      setSearchQuery(projectId, "");
    }
    setKeyboardHint(null);
    onFilterChange?.();
    searchInputRef.current?.focus();
  };

  const handleSearchKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (
      isImeComposingEvent(event, isComposingRef.current) ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey
    ) {
      return;
    }
    if (event.key === "Escape" && searchQuery) {
      event.preventDefault();
      event.stopPropagation();
      handleResetFilters(false);
      return;
    }
    if (event.key === "ArrowDown" && filteredCards.length > 0) {
      event.preventDefault();
      focusRowTriggerAt(0);
      return;
    }
    if (event.key === "Enter" && !event.repeat) {
      if (filteredCards.length === 0) return;
      event.preventDefault();
      if (filteredCards.length === 1) {
        const onlyCard = filteredCards[0];
        if (!onlyCard?.run) {
          setKeyboardHint("연결된 실행이 없는 작업입니다.");
          return;
        }
        const escapedKey = escapeAttrValue(onlyCard.key);
        const button =
          listContainerRef.current?.querySelector<HTMLButtonElement>(
            `[data-af-card-key="${escapedKey}"][data-af-nav-control="title"]`,
          ) ??
          listContainerRef.current?.querySelector<HTMLButtonElement>(
            `[data-af-card-key="${escapedKey}"][data-af-nav-control="run"]`,
          ) ??
          null;
        onSelectRun?.(onlyCard.run, {
          cardKey: onlyCard.key,
          runId: onlyCard.run,
          control: button?.dataset.afNavControl === "run" ? "run" : "title",
          element: button,
        });
        return;
      }
      if (focusRowTriggerAt(0)) {
        setKeyboardHint("실행 번호를 확인하고 선택하세요.");
      }
    }
  };

  const handleRowsKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (
      (event.key !== "ArrowDown" && event.key !== "ArrowUp") ||
      isImeComposingEvent(event, isComposingRef.current) ||
      event.altKey ||
      event.ctrlKey ||
      event.metaKey
    ) {
      return;
    }
    const target = event.currentTarget;
    const currentRow = target.closest<HTMLElement>("[data-af-card-row]");
    if (!currentRow) return;
    const neighbor =
      event.key === "ArrowDown" ? currentRow.nextElementSibling : currentRow.previousElementSibling;
    if (!(neighbor instanceof HTMLElement) || !neighbor.hasAttribute("data-af-card-row")) {
      return;
    }
    const preferredControl = target.getAttribute("data-af-nav-control") === "run" ? "run" : "title";
    const nextButton =
      neighbor.querySelector<HTMLElement>(`[data-af-nav-control="${preferredControl}"]`) ??
      neighbor.querySelector<HTMLElement>('[data-af-nav-control="title"]') ??
      neighbor.querySelector<HTMLElement>('[data-af-nav-control="run"]');
    if (nextButton) {
      event.preventDefault();
      nextButton.focus();
    }
  };
  const scopeGrade =
    project?.scope?.grade ??
    runs.find((run) => run.scope?.grade)?.scope?.grade ??
    afState?.scope?.grade ??
    diagnosedScope?.grade;
  const bestEffortEnv = isBestEffortGrade(scopeGrade);

  useEffect(() => {
    setRequestBanners((current) => {
      const entries = Object.entries(current);
      if (entries.length === 0) return current;
      const now = Date.now();
      let changed = false;
      const next: Record<string, AfRequestBannerRecord> = {};
      for (const [key, banner] of entries) {
        const updated = reachable
          ? reconcileBannerWithBoard(banner, project, afState, true, now)
          : applyConnectivityChange(banner, false, now);
        if (updated !== banner) changed = true;
        if (updated.kind !== "none") {
          next[key] = updated;
        } else {
          changed = true;
        }
      }
      return changed ? next : current;
    });
  }, [project, afState, reachable]);

  const startKey = `${projectId}:start`;
  recordAfSnapshotCards(afState);

  const clearTargetTimer = (targetKey: string, expectedAttemptId?: number) => {
    const existing = deadlineTimersRef.current.get(targetKey);
    if (!existing) return;
    if (expectedAttemptId !== undefined && existing.attemptId !== expectedAttemptId) return;
    clearTimeout(existing.timer);
    deadlineTimersRef.current.delete(targetKey);
  };

  const clearPendingForAttempt = (pendingKey: string, attemptId: number) => {
    if (pendingAttemptRef.current.get(pendingKey) !== attemptId) return;
    pendingAttemptRef.current.delete(pendingKey);
    setPending((current) => {
      if (!current.has(pendingKey)) return current;
      const remaining = new Set(current);
      remaining.delete(pendingKey);
      return remaining;
    });
  };

  const reconcileTargetWithSnapshot = (targetKey: string, snap: Snapshot | undefined) => {
    if (!snap || !reachableRef.current) return;
    const snapAf = snap.af;
    const snapProject = snapAf?.projects.find((p) => p.id === projectId);
    const now = Date.now();
    setRequestBanners((current) => {
      const banner = current[targetKey];
      if (!banner || banner.kind === "none") return current;
      const updated = reconcileBannerWithBoard(banner, snapProject, snapAf, true, now);
      if (updated === banner) return current;
      if (updated.kind === "none") {
        const { [targetKey]: _removed, ...rest } = current;
        return rest;
      }
      return { ...current, [targetKey]: updated };
    });
  };

  const reconcileAfterAmbiguous = async (targetKey: string) => {
    reconcileTargetWithSnapshot(targetKey, queryClient.getQueryData<Snapshot>(snapshotKey));
    try {
      await queryClient.refetchQueries({ queryKey: snapshotKey });
    } catch (err) {
      void err;
      return;
    }
    const fresh = queryClient.getQueryData<Snapshot>(snapshotKey);
    const queryState = queryClient.getQueryState(snapshotKey);
    if (queryState?.status === "success" && fresh) {
      reconcileTargetWithSnapshot(targetKey, fresh);
    }
  };

  const runPinnedAbort = async (target: PinnedAbortTarget, cardOrigin?: string | null) => {
    if (effectiveMutationsLocked) return;
    const targetId = pinnedTargetId(target);
    const pendingKey = `${projectId}:cancel:${targetId}`;
    const attemptId = attemptSeqRef.current + 1;
    attemptSeqRef.current = attemptId;

    const diagTarget = {
      projectId,
      runId: target.kind === "run" ? target.run : null,
      requestId: target.kind === "request" ? target.requestId : null,
      origin: cardOrigin ?? null,
    };
    recordUiCancelClick(diagTarget);

    clearTargetTimer(targetId);
    pendingAttemptRef.current.set(pendingKey, attemptId);
    setPending((current) => new Set(current).add(pendingKey));
    setRequestBanners((current) => ({
      ...current,
      [targetId]: createRequestingBanner(target, attemptId, Date.now()),
    }));

    const timer = setTimeout(() => {
      clearTargetTimer(targetId, attemptId);
      setRequestBanners((current) => {
        const existing = current[targetId];
        if (!existing) return current;
        const expired = applyAbortDeadline(existing, attemptId, Date.now());
        if (expired === existing) return current;
        return { ...current, [targetId]: expired };
      });
      clearPendingForAttempt(pendingKey, attemptId);
      void reconcileAfterAmbiguous(targetId);
    }, abortDeadlineMs);
    deadlineTimersRef.current.set(targetId, { attemptId, timer });

    try {
      const result = await client.afOp(target.op, target.body);
      clearTargetTimer(targetId, attemptId);
      recordUiCancelAfResponse(diagTarget);

      setRequestBanners((current) => {
        const existing = current[targetId];
        if (!existing) return current;
        const updated = applyAbortResponse(
          existing,
          attemptId,
          { kind: "result", result },
          Date.now(),
        );
        if (updated === existing) return current;
        if (updated.kind === "none") {
          const { [targetId]: _removed, ...rest } = current;
          return rest;
        }
        return { ...current, [targetId]: updated };
      });

      const resultBestEffort = isBestEffortStdout(result.stdout) || bestEffortEnv;
      if ((result.code === 0 || result.code === 4) && resultBestEffort) {
        setBestEffortNotice((prev) => ({ seq: (prev?.seq ?? 0) + 1, trigger: "cancel" }));
      }
      await queryClient.refetchQueries({ queryKey: snapshotKey });
      scheduleProjectionSync();
    } catch (error) {
      clearTargetTimer(targetId, attemptId);
      if (error instanceof ApiRequestError && error.status === 403) {
        setReadOnlyDenied(true);
      }
      setRequestBanners((current) => {
        const existing = current[targetId];
        if (!existing) return current;
        const updated = applyAbortResponse(
          existing,
          attemptId,
          { kind: "error", error },
          Date.now(),
        );
        if (updated === existing) return current;
        if (updated.kind === "none") {
          const { [targetId]: _removed, ...rest } = current;
          return rest;
        }
        return { ...current, [targetId]: updated };
      });
      void reconcileAfterAmbiguous(targetId);
    } finally {
      clearPendingForAttempt(pendingKey, attemptId);
    }
  };

  const executeAf =
    (actionKey: string, cancelKey = actionKey, card?: AfCard): ExecuteAf =>
    async (op, body, successMsg) => {
      if (
        (op === "start" && effectiveStartLocked) ||
        (op !== "start" && effectiveMutationsLocked)
      ) {
        return false;
      }
      const isCancel = op === "abort" || op === "abort-run";
      const key = isCancel ? cancelKey : actionKey;
      const diagTarget = isCancel
        ? {
            projectId,
            runId: typeof body.run === "string" ? body.run : (card?.run ?? null),
            requestId:
              typeof body.request_id === "string" ? body.request_id : (card?.request_id ?? null),
            origin: typeof body.card === "string" ? `card:${body.card}` : (card?.origin ?? null),
          }
        : null;
      if (diagTarget) recordUiCancelClick(diagTarget);
      if (op === "start") setStartRefusal(null);
      setPending((current) => new Set(current).add(key));
      try {
        const result = await client.afOp(op, body);
        if (diagTarget) recordUiCancelAfResponse(diagTarget);
        await queryClient.refetchQueries({ queryKey: snapshotKey });
        scheduleProjectionSync();
        const resultBestEffort = isBestEffortStdout(result.stdout) || bestEffortEnv;
        if (op === "start" && result.code === 0 && resultBestEffort && !hasShownStartNotice) {
          setHasShownStartNotice(true);
          setBestEffortNotice((prev) => ({ seq: (prev?.seq ?? 0) + 1, trigger: "start" }));
        } else if (
          (op === "abort" || op === "abort-run") &&
          (result.code === 0 || result.code === 4) &&
          resultBestEffort
        ) {
          setBestEffortNotice((prev) => ({ seq: (prev?.seq ?? 0) + 1, trigger: "cancel" }));
        }
        if (result.code === 4 && op === "resume") {
          toast.warning("정리가 남아 있어 작업을 재개하지 못했습니다.");
        } else if (result.code === 4 && op === "merge") {
          toast.warning(t("project.mergeUnconfirmed"));
        } else if (result.code === 4) {
          toast.info(afPendingMessage(op));
        } else {
          toast.success(successMsg);
        }
        return result.code === 0;
      } catch (err) {
        const reason = err instanceof Error ? err.message : String(err);
        const startReason =
          op === "start" && err instanceof ApiRequestError ? explainStartRefusal(err.stdout) : null;
        const description =
          startReason ??
          (op === "gc" && err instanceof ApiRequestError && err.code === "capability_unavailable"
            ? GC_UNSUPPORTED_MESSAGE
            : reason);
        if (err instanceof ApiRequestError && err.status === 403) {
          setReadOnlyDenied(true);
        }
        if (op === "start") {
          if (err instanceof ApiRequestError) {
            setStartRefusal({
              message: reason,
              status: err.status,
              code: err.code,
              exitCode: err.exitCode,
              stdout: err.stdout,
              stderr: err.stderr,
              diagnostic: err.diagnostic,
            });
          } else {
            setStartRefusal({ message: reason });
          }
        }
        if (op === "merge" && err instanceof ApiRequestError && err.timedOut) {
          toast.warning(t("project.mergeUnconfirmed"));
        } else {
          toast.error("조작 실패", { description });
        }
        return false;
      } finally {
        setPending((current) => {
          const remaining = new Set(current);
          remaining.delete(key);
          return remaining;
        });
      }
    };

  const rereadBoard = () => {
    void queryClient.refetchQueries({ queryKey: snapshotKey });
  };

  const allBanners = Object.values(requestBanners).filter((banner) => banner.kind !== "none");
  const visibleCardKeys = new Set(cards.map((card) => card.key));
  const orphanBanners = allBanners.filter((banner) => !visibleCardKeys.has(banner.target.cardKey));

  const editWorkflowsButton = (
    <Button
      size="sm"
      variant="outline"
      data-testid="af-action-edit-workflows"
      className="border-[var(--line-2)] bg-[var(--s2)] shadow-[inset_0_1px_0_var(--hl)] hover:bg-[var(--s3)]"
      onClick={() => {
        setWorkflowDialogCompositionId(null);
        setWorkflowDialogOpen(true);
      }}
    >
      <GitBranch className="mr-1 size-3" />
      작업 흐름 편집
    </Button>
  );

  const startButton = (
    <div className="flex flex-wrap items-center gap-2">
      {editWorkflowsButton}
      <Button
        size="sm"
        variant="outline"
        disabled={effectiveStartLocked}
        data-testid="af-action-new-task"
        className="border-[var(--line-2)] bg-[var(--s2)] shadow-[inset_0_1px_0_var(--hl)] hover:bg-[var(--s3)]"
        onClick={() => {
          setStartRefusal(null);
          setStartCard(null);
        }}
      >
        <Plus className="mr-1 size-3" />새 작업 시작
      </Button>
    </div>
  );

  const capacityBadge = capacity ? (
    <span
      data-testid="af-capacity-badge"
      className="chip t-3xs py-0.5 font-mono tabular-nums text-[var(--fg3)]"
    >
      동시 실행: {capacity.counted} /{" "}
      {capacity.max_live_runs === 0 ? "무제한" : capacity.max_live_runs}
      {queuedCount > 0 ? ` · 대기 ${queuedCount}` : ""}
    </span>
  ) : null;

  return (
    <>
      {readOnlyDenied && (
        <div
          role="alert"
          data-testid="af-board-readonly-banner"
          className="mb-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--refusal)_40%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_10%,var(--s1))] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--refusal)]"
        >
          <ShieldAlert className="mt-[var(--s1u)] size-4 shrink-0" />
          <span>읽기 전용 권한으로 작업판 변경(시작·일시중지·재개·중단)이 잠겼습니다.</span>
        </div>
      )}
      {bestEffortNotice && (
        <div
          key={bestEffortNotice.seq}
          role="alert"
          data-testid="af-best-effort-notice"
          className="mb-3 flex items-start justify-between gap-3 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-4 py-3 text-xs text-[var(--needs)] shadow-[var(--lift-1)]"
        >
          <div className="flex items-start gap-2">
            <ShieldAlert className="mt-0.5 size-4 shrink-0" />
            <span>{BEST_EFFORT_NOTICE}</span>
          </div>
          <Button
            size="sm"
            variant="ghost"
            className="h-6 px-2 text-2xs"
            data-testid="af-best-effort-dismiss"
            onClick={() => setBestEffortNotice(null)}
          >
            <X className="size-3" />
          </Button>
        </div>
      )}
      {orphanBanners.length > 0 && (
        <div className="mb-3 space-y-2">
          {orphanBanners.map((banner) => {
            const targetId = pinnedTargetId(banner.target);
            const targetBusy = pending.has(`${projectId}:cancel:${targetId}`);
            return (
              <AfRequestBanner
                key={targetId}
                banner={banner}
                reachable={reachable}
                busy={targetBusy || effectiveMutationsLocked}
                onRetry={(item) => void runPinnedAbort(item.target)}
                onReread={rereadBoard}
              />
            );
          })}
        </div>
      )}
      {empty ? (
        <div
          data-testid="af-cards-empty"
          className="space-y-3 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-4 py-8 text-center text-xs text-[var(--fg3)]"
        >
          <p>등록된 AgentFlow 작업(카드)이 없습니다.</p>
          {capacityBadge && <div className="flex justify-center">{capacityBadge}</div>}
          <div className="flex justify-center">{startButton}</div>
        </div>
      ) : (
        <div className="lst ds-card-enter" data-testid="af-card-list">
          <div className="flex flex-wrap items-center justify-between gap-2 bg-[var(--sunk)] px-4 py-2.5 [box-shadow:inset_0_-1px_0_var(--line)]">
            <div className="flex flex-wrap items-center gap-2">
              <span className="t-3xs caps text-[var(--fg4)]">작업 카드 목록</span>
              <span
                data-testid="af-task-count"
                className="chip t-3xs py-0.5 font-mono tabular-nums text-[var(--fg3)]"
              >
                {hasActiveFilter ? `${filteredCards.length} / ${cards.length}` : `${cards.length}`}
              </span>
              {capacityBadge}
            </div>
            {startButton}
          </div>
          {cards.length > 0 && (
            <div
              data-testid="af-task-search-bar"
              className="flex flex-wrap items-center gap-2 bg-[var(--s1)] px-4 py-2.5 [box-shadow:inset_0_-1px_0_var(--line)]"
            >
              <div className="flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--bg)] px-[var(--s3u)] transition-colors focus-within:border-[var(--ember)] focus-within:ring-2 focus-within:ring-inset focus-within:ring-[color-mix(in_oklch,var(--ember)_36%,transparent)] max-sm:min-w-full md:min-h-9">
                <Search className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                <input
                  ref={searchInputRefCallback}
                  type="search"
                  value={searchQuery}
                  autoComplete="off"
                  aria-label="작업 검색"
                  aria-keyshortcuts="/"
                  placeholder="제목, 실행 번호, PR #번호"
                  data-testid="af-task-search-input"
                  onChange={(event) => handleQueryChange(event.target.value)}
                  onCompositionStart={() => {
                    isComposingRef.current = true;
                  }}
                  onCompositionEnd={() => {
                    isComposingRef.current = false;
                  }}
                  onKeyDown={handleSearchKeyDown}
                  className="min-w-0 flex-1 appearance-none bg-transparent py-1.5 text-xs text-[var(--fg)] placeholder:text-[var(--fg4)] focus:outline-none [&::-webkit-search-cancel-button]:hidden [&::-webkit-search-cancel-button]:appearance-none [&::-webkit-search-decoration]:appearance-none"
                />
                {searchQuery ? (
                  <button
                    type="button"
                    aria-label="검색어 지우기"
                    data-testid="af-task-search-clear"
                    onClick={() => handleResetFilters(false)}
                    className="inline-flex size-7 shrink-0 cursor-pointer items-center justify-center rounded-[var(--r-sm)] text-[var(--fg3)] transition-colors hover:bg-[var(--s2)] hover:text-[var(--fg)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ember)]"
                  >
                    <X className="size-3.5" aria-hidden="true" />
                  </button>
                ) : (
                  <kbd className="hidden shrink-0 rounded border border-[var(--line)] px-1.5 py-0.5 font-mono text-3xs text-[var(--fg4)] sm:inline-flex">
                    /
                  </kbd>
                )}
              </div>
              <div className="relative shrink-0 max-md:max-w-[160px]">
                <select
                  aria-label="작업 상태"
                  data-testid="af-task-state-filter"
                  value={stateFilter}
                  onChange={(event) => handleStateFilterChange(event.target.value)}
                  className="min-h-11 w-full cursor-pointer rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--bg)] pl-[var(--s3u)] text-xs text-[var(--fg)] transition-colors focus-visible:border-[var(--ember)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklch,var(--ember)_28%,transparent)] md:min-h-9"
                >
                  <option value="">모든 상태</option>
                  {stateOptions.map((state) => (
                    <option key={state} value={state}>
                      {formatTaskStateLabel(state)}
                    </option>
                  ))}
                </select>
              </div>
              {keyboardHint && (
                <p
                  role="status"
                  data-testid="af-task-search-status"
                  className="w-full text-2xs text-[var(--fg3)]"
                >
                  {keyboardHint}
                </p>
              )}
            </div>
          )}
          <div ref={listContainerRef} data-testid="af-card-rows">
            {filteredCards.length > 0 ? (
              filteredCards.map((card) => {
                const run = card.run ? runMap.get(card.run) : undefined;
                const pr = card.run ? prMap.get(card.run) : undefined;
                const cancelTarget = card.run
                  ? `run:${card.run}`
                  : card.request_id
                    ? `request:${card.request_id}`
                    : `key:${card.key}`;
                const actionKey = `${projectId}:card:${card.key}:${cancelTarget}`;
                const cancelKey = `${projectId}:cancel:${cancelTarget}`;
                const cancelBusy = pending.has(cancelKey);
                const cardBanners = allBanners.filter(
                  (banner) => banner.target.cardKey === card.key,
                );
                const attachBlocked = findCardAttachBlocked(afState?.attach, projectId, card);
                return (
                  <AfCardRow
                    key={`${projectId}:${card.key}`}
                    projectId={projectId}
                    card={card}
                    matchingRun={run}
                    matchingPr={pr}
                    attachBlocked={attachBlocked}
                    capacity={capacity}
                    grade={
                      run?.scope?.grade ??
                      project?.scope?.grade ??
                      afState?.scope?.grade ??
                      diagnosedScope?.grade
                    }
                    containment={
                      run?.scope?.containment ??
                      project?.scope?.containment ??
                      afState?.scope?.containment ??
                      diagnosedScope?.containment
                    }
                    selectedRunId={selectedRunId}
                    onSelectRun={onSelectRun}
                    onNavKeyDown={handleRowsKeyDown}
                    onRestart={() => {
                      setStartRefusal(null);
                      setStartCard(card);
                    }}
                    busy={pending.has(actionKey) || cancelBusy}
                    cancelBusy={cancelBusy}
                    startLocked={effectiveStartLocked}
                    mutationsLocked={effectiveMutationsLocked}
                    reachable={reachable}
                    requestBanners={cardBanners}
                    onAbortTarget={(target) => void runPinnedAbort(target, card.origin)}
                    onRetryBanner={(banner) => void runPinnedAbort(banner.target, card.origin)}
                    onRereadBoard={rereadBoard}
                    executeAf={executeAf(actionKey, cancelKey, card)}
                    onRenderReport={(report) => void client.reportAfRender(report).catch(() => {})}
                  />
                );
              })
            ) : cards.length > 0 ? (
              <div
                data-testid="af-cards-search-empty"
                className="flex flex-col items-center gap-2.5 px-4 py-10 text-center text-xs text-[var(--fg3)]"
              >
                <Search className="size-4 text-[var(--fg4)]" aria-hidden="true" />
                <p className="font-medium text-[var(--fg)]">일치하는 작업이 없습니다</p>
                <p>검색어나 상태를 바꿔 보세요.</p>
                <Button
                  size="sm"
                  variant="outline"
                  data-testid="af-task-search-reset"
                  onClick={() => handleResetFilters(true)}
                >
                  조건 초기화
                </Button>
              </div>
            ) : null}
          </div>
        </div>
      )}
      {startCard !== undefined && (
        <AfStartDialog
          projectId={projectId}
          card={startCard}
          presets={afState?.presets}
          activeCards={activeCards}
          refusal={startRefusal}
          refusalMessage={startRefusal?.message ?? null}
          busy={pending.has(startKey)}
          startLocked={effectiveStartLocked}
          bestEffortNotice={bestEffortEnv && !hasShownStartNotice}
          executeAf={executeAf(startKey)}
          onEditWorkflow={(compositionId) => {
            setWorkflowDialogCompositionId(compositionId);
            setWorkflowDialogOpen(true);
          }}
          onOpenChange={(open) => {
            if (!open) {
              setStartRefusal(null);
              setStartCard(undefined);
            }
          }}
        />
      )}
      {workflowDialogOpen && (
        <AfWorkflowDialog
          open={workflowDialogOpen}
          projectId={projectId}
          initialCompositionId={workflowDialogCompositionId}
          onOpenChange={setWorkflowDialogOpen}
        />
      )}
    </>
  );
}
