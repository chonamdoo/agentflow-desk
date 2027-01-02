import type { Session } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCcw } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { Badge, Button, type DsStatusTone, Well } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type {
  SwarmBatchDetail,
  SwarmBatchRevisedSlice,
  SwarmBatchSliceDetail,
  SwarmBatchSliceStatus,
  SwarmBatchState,
} from "@/lib/api/feature-apis";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import {
  fetchPmWorkTasks,
  pmWorkTasksKeys,
  resumePmWorkTask,
  type WorkTaskItem,
  workTaskErrorMessageKo,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import {
  getSwarmBatchSyncEpoch,
  reconcileSwarmBatchList,
  reconcileSwarmBatchListReadOnly,
  settleSwarmBatchesRefresh,
  swarmBatchesQueryKey,
} from "@/lib/swarm-batch-events";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import {
  PlanWorkflow,
  planRefusalToast,
  type ShownWorkflows,
  shownWorkflows,
} from "./plan-workflow";
import { PmWorkTasksMobileTrigger } from "./pm-work-tasks-panel";
import { SwarmReviseForm } from "./swarm-revise";
import { UnblockLink } from "./unblock-link";

const VISIBLE_BATCH_STATES = new Set<SwarmBatchState>([
  "proposed",
  "active",
  "partial_failure",
  "conflict",
]);

function batchMeta(state: SwarmBatchState): {
  readonly titleKey: MessageKey;
  readonly badgeKey: MessageKey;
  readonly tone: DsStatusTone;
} {
  switch (state) {
    case "partial_failure":
      return {
        titleKey: "role.swarmPartialTitle",
        badgeKey: "role.swarmStatePartialFailure",
        tone: "failed",
      };
    case "conflict":
      return {
        titleKey: "role.swarmConflictTitle",
        badgeKey: "role.swarmStateConflict",
        tone: "refusal",
      };
    case "active":
      return {
        titleKey: "role.swarmActiveTitle",
        badgeKey: "role.swarmStateActive",
        tone: "running",
      };
    default:
      return {
        titleKey: "role.swarmReview",
        badgeKey: "role.swarmStateProposed",
        tone: "needs",
      };
  }
}

function sliceStatusMeta(status: SwarmBatchSliceStatus): {
  readonly labelKey: MessageKey;
  readonly tone: DsStatusTone;
} {
  switch (status) {
    case "running":
      return { labelKey: "role.swarmSliceStatusRunning", tone: "running" };
    case "done":
      return { labelKey: "role.swarmSliceStatusDone", tone: "done" };
    case "merged":
      return { labelKey: "role.swarmSliceStatusMerged", tone: "merged" };
    case "failed":
      return { labelKey: "role.swarmSliceStatusFailed", tone: "failed" };
    case "withdrawn":
      return { labelKey: "role.swarmSliceStatusWithdrawn", tone: "failed" };
    case "cancelled":
      return { labelKey: "role.swarmSliceStatusCancelled", tone: "idle" };
    case "unknown":
      return { labelKey: "role.swarmSliceStatusUnknown", tone: "needs" };
    default:
      return { labelKey: "role.swarmSliceStatusProposed", tone: "idle" };
  }
}

function isUnknownSlice(slice: SwarmBatchSliceDetail): boolean {
  return slice.status === "unknown";
}

function isKnownFailedRetryable(slice: SwarmBatchSliceDetail): boolean {
  return slice.retryable && (slice.status === "failed" || slice.status === "withdrawn");
}

function isSliceRetryEligible(slice: SwarmBatchSliceDetail): boolean {
  return isKnownFailedRetryable(slice) || (slice.retryable && isUnknownSlice(slice));
}

function isTaskTerminalOrRunning(task: WorkTaskItem | undefined): boolean {
  if (!task) return false;
  const meta = workTaskStatusMeta(task.status, task.reason);
  return meta.tone === "done" || meta.tone === "running";
}

function isSliceRetryAllowed(
  slice: SwarmBatchSliceDetail,
  matchedTask: WorkTaskItem | undefined,
): boolean {
  if (isTaskTerminalOrRunning(matchedTask)) return false;
  if (slice.ref.trim().length === 0) return false;
  if (matchedTask) {
    if (matchedTask.canResume) return true;
    return matchedTask.status === "failed" && isSliceRetryEligible(slice);
  }
  return isSliceRetryEligible(slice);
}

function isSliceEffectivelyUnknown(
  slice: SwarmBatchSliceDetail,
  matchedTask: WorkTaskItem | undefined,
): boolean {
  if (matchedTask) return false;
  return isUnknownSlice(slice);
}

function knownFailedRetryRefs(
  batch: SwarmBatchDetail,
  sharedTasks: readonly WorkTaskItem[] | undefined,
): string[] {
  return batch.slices
    .filter((slice) => {
      const matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice);
      return (
        !isSliceEffectivelyUnknown(slice, matchedTask) &&
        isKnownFailedRetryable(slice) &&
        isSliceRetryAllowed(slice, matchedTask)
      );
    })
    .map((slice) => slice.ref.trim())
    .filter((ref) => ref.length > 0);
}

function unknownSliceCount(
  batch: SwarmBatchDetail,
  sharedTasks: readonly WorkTaskItem[] | undefined,
): number {
  const fromSlices = batch.slices.filter((slice) =>
    isSliceEffectivelyUnknown(slice, matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)),
  ).length;
  if (sharedTasks !== undefined) {
    const resolvedIds = new Set(
      batch.slices
        .filter((slice) => Boolean(matchWorkTaskForSlice(sharedTasks, batch.batchId, slice)))
        .map((slice) => slice.sliceId),
    );
    const unresolvedIntegration = (batch.integration?.unknownSliceIds ?? []).filter(
      (id) => !resolvedIds.has(id),
    ).length;
    return Math.max(fromSlices, unresolvedIntegration);
  }
  return Math.max(fromSlices, batch.integration?.unknownSliceIds.length ?? 0);
}

function scopeWarningReason(batch: SwarmBatchDetail, fallback: string): string | null {
  if (batch.scope?.degraded) return batch.scope.degraded;
  if (
    batch.state === "conflict" ||
    (batch.scope?.conflicts.length ?? 0) > 0 ||
    (batch.scope?.scopeDrift.length ?? 0) > 0
  ) {
    return fallback;
  }
  return null;
}

function useSwarmBatchesQuery(projectId: string | undefined, updatedAt: string | undefined) {
  const { orchestration } = useClient();
  const cache = useQueryClient();
  const enabled = Boolean(projectId && updatedAt);
  const query = useQuery({
    queryKey: swarmBatchesQueryKey(projectId ?? "", updatedAt ?? ""),
    enabled,
    queryFn: async ({ signal }) => {
      const targetProjectId = projectId ?? "";
      const readEpoch = getSwarmBatchSyncEpoch(cache, targetProjectId);
      const response = await orchestration.listBatches(targetProjectId, { state: "all" });
      if (signal.aborted) {
        throw new DOMException("Swarm batch query cancelled", "AbortError");
      }
      return reconcileSwarmBatchList(cache, targetProjectId, response, readEpoch);
    },
    placeholderData: (previous, previousQuery) =>
      projectId && previousQuery?.queryKey[1] === projectId && previous
        ? reconcileSwarmBatchListReadOnly(cache, projectId, previous)
        : undefined,
    retry: false,
  });
  const reconciledData =
    projectId && query.data
      ? reconcileSwarmBatchListReadOnly(cache, projectId, query.data)
      : undefined;
  return { query, reconciledData };
}

export function useHasProposedSwarmBatch(
  projectId: string | undefined,
  updatedAt: string | undefined,
): boolean {
  const { reconciledData } = useSwarmBatchesQuery(projectId, updatedAt);
  return Boolean(reconciledData?.batches.some((batch) => batch.state === "proposed"));
}

export function usePmHasProposedSwarm(session: Session | undefined): boolean {
  return useHasProposedSwarmBatch(
    session?.role === "pm" ? (session.projectId ?? undefined) : undefined,
    session?.role === "pm" ? session.updatedAt : undefined,
  );
}

export function PmSessionAboveComposer({ session }: { session: Session }) {
  if (session.role !== "pm") return null;
  return (
    <>
      {session.projectId ? (
        <SwarmApproval
          projectId={session.projectId}
          sessionId={session.id}
          updatedAt={session.updatedAt}
        />
      ) : null}
      <PmWorkTasksMobileTrigger sessionId={session.id} />
    </>
  );
}

function matchWorkTaskForSlice(
  tasks: readonly WorkTaskItem[] | undefined,
  batchId: string,
  slice: SwarmBatchSliceDetail,
): WorkTaskItem | undefined {
  if (!tasks || tasks.length === 0) return undefined;
  return (
    tasks.find((task) => task.id === slice.sliceId) ??
    tasks.find((task) => task.batchId === batchId && task.ref === slice.ref)
  );
}

export function SwarmApproval({
  projectId,
  sessionId,
  updatedAt,
}: {
  projectId: string;
  sessionId?: string;
  updatedAt: string;
}) {
  const { lang, t } = useI18n();
  const { orchestration } = useClient();
  const cache = useQueryClient();
  const workTasksEnabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const inFlightBatchesRef = useRef<Set<string>>(new Set());
  const actionLocked = useConnectionStore(
    (s) => draftsLocked(s) || s.viewOnly || s.hostMode !== "normal",
  );

  const { query: batchesQuery, reconciledData } = useSwarmBatchesQuery(projectId, updatedAt);
  const workTasksQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId ?? ""),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId ?? "", signal),
    enabled: Boolean(sessionId && workTasksEnabled),
    retry: false,
  });
  const sharedTasks =
    workTasksQuery.data &&
    workTasksQuery.data.sessionId === sessionId &&
    workTasksQuery.data.projectId === projectId
      ? workTasksQuery.data.tasks
      : undefined;

  const settleBatch = async (scopeProjectId: string, batchId: string) => {
    try {
      await settleSwarmBatchesRefresh(cache, scopeProjectId);
      if (sessionId) {
        await cache.invalidateQueries({ queryKey: pmWorkTasksKeys.all(sessionId) });
      }
    } finally {
      inFlightBatchesRef.current.delete(batchId);
    }
  };

  const decide = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      scopeProjectId,
      batchId,
      planSha,
      action,
      shown,
    }: {
      scopeProjectId: string;
      batchId: string;
      planSha: string;
      action: "approve" | "reject";
      shown: ShownWorkflows;
    }) => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      return orchestration.decideBatch(scopeProjectId, batchId, planSha, action, ...shown);
    },
    onSuccess: (result, { action }) => {
      if (result.dispatchError) {
        const started = t("role.swarmStarted", {
          count: result.slices.filter((s) => s.afRunId).length,
        });
        toast.error(...planRefusalToast(result.dispatchError, t, started, true));
        return;
      }
      if (action === "reject") toast.success(t("role.swarmRejected"));
      else {
        toast.info(
          t("role.swarmStarted", { count: result.slices.filter((s) => s.afRunId).length }),
        );
      }
    },
    onError: (error) => toast.error(...planRefusalToast(error, t)),
    onSettled: (_data, _error, { scopeProjectId, batchId }) => settleBatch(scopeProjectId, batchId),
  });

  const retry = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      scopeProjectId,
      batchId,
      planSha,
      sliceRefs,
    }: {
      scopeProjectId: string;
      batchId: string;
      planSha: string;
      sliceRefs: readonly string[];
    }) => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      return orchestration.retryBatch(scopeProjectId, batchId, planSha, sliceRefs);
    },
    onSuccess: (result) => {
      const summary = t("role.swarmRetrySummary", {
        retried: result.retried.length,
        preserved: result.preserved.length,
        unknown: result.unknown.length,
      });
      if (result.dispatchError) {
        toast.error(...planRefusalToast(result.dispatchError, t, summary, true));
        return;
      }
      toast.success(summary);
    },
    onError: (error) => toast.error(...planRefusalToast(error, t, undefined, true)),
    onSettled: (_data, _error, { scopeProjectId, batchId }) => settleBatch(scopeProjectId, batchId),
  });

  const resumeSingleTask = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      targetSessionId,
      taskId,
    }: {
      scopeProjectId: string;
      batchId: string;
      targetSessionId: string;
      taskId: string;
      preservedCount: number;
      unknownCount: number;
    }) => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      return resumePmWorkTask(targetSessionId, taskId);
    },
    onSuccess: (_data, vars) => {
      toast.success(
        t("role.swarmRetrySummary", {
          retried: 1,
          preserved: vars.preservedCount,
          unknown: vars.unknownCount,
        }),
      );
    },
    onError: (error) => toast.error(workTaskErrorMessageKo(error)),
    onSettled: (_data, _error, { scopeProjectId, batchId }) => settleBatch(scopeProjectId, batchId),
  });

  const refreshFailed = batchesQuery.isError;
  const workTasksLoadFailed = Boolean(sessionId && workTasksEnabled && workTasksQuery.isError);
  const workTasksInitialLoading = Boolean(
    sessionId && workTasksEnabled && workTasksQuery.isPending,
  );
  const [revisingBatchId, setRevisingBatchId] = useState<string | null>(null);

  const revise = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      scopeProjectId,
      batch,
      slices,
    }: {
      scopeProjectId: string;
      batch: SwarmBatchDetail;
      slices: readonly SwarmBatchRevisedSlice[];
    }) => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      return orchestration.reviseBatch(scopeProjectId, batch, slices);
    },
    onSuccess: () => setRevisingBatchId(null),
    onError: (error) => toast.error(...planRefusalToast(error, t)),
    onSettled: (_data, _error, { scopeProjectId, batch }) =>
      settleBatch(scopeProjectId, batch.batchId),
  });

  const handleRevise = (batch: SwarmBatchDetail, slices: readonly SwarmBatchRevisedSlice[]) => {
    if (!canAct()) return;
    inFlightBatchesRef.current.add(batch.batchId);
    revise.mutate({ scopeProjectId: projectId, batch, slices });
  };

  const isBusy =
    decide.isPending ||
    revise.isPending ||
    retry.isPending ||
    resumeSingleTask.isPending ||
    batchesQuery.isFetching ||
    batchesQuery.isPlaceholderData ||
    refreshFailed ||
    workTasksLoadFailed ||
    workTasksInitialLoading;

  const canAct = () => !actionLocked && !isBusy && inFlightBatchesRef.current.size === 0;

  const handleDecide = (batch: SwarmBatchDetail, action: "approve" | "reject") => {
    if (!canAct()) return;
    const { batchId, planSha } = batch;
    const shown: ShownWorkflows = action === "approve" ? shownWorkflows(batch.slices) : [];
    inFlightBatchesRef.current.add(batchId);
    decide.mutate({ scopeProjectId: projectId, batchId, planSha, action, shown });
  };

  const handleRetry = (batch: SwarmBatchDetail, sliceRefs: readonly string[]) => {
    const refs = sliceRefs.map((ref) => ref.trim());
    if (refs.length === 0 || refs.some((ref) => ref.length === 0)) return;
    const eligibleRefs = new Set(
      batch.slices
        .filter((slice) => {
          const matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice);
          return isSliceRetryAllowed(slice, matchedTask);
        })
        .map((slice) => slice.ref.trim()),
    );
    if (refs.some((ref) => !eligibleRefs.has(ref))) return;
    if (!canAct()) return;
    inFlightBatchesRef.current.add(batch.batchId);
    retry.mutate({
      scopeProjectId: projectId,
      batchId: batch.batchId,
      planSha: batch.planSha,
      sliceRefs: refs,
    });
  };

  const handleRetrySingleSlice = (
    batch: SwarmBatchDetail,
    slice: SwarmBatchSliceDetail,
    matchedTask: WorkTaskItem | undefined,
  ) => {
    if (!isSliceRetryAllowed(slice, matchedTask)) return;
    if (sessionId && matchedTask?.canResume) {
      if (!canAct()) return;
      let preservedCount = 0;
      let unknownCount = 0;
      for (const other of batch.slices) {
        if (other.ref === slice.ref) continue;
        const otherTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, other);
        if (isSliceEffectivelyUnknown(other, otherTask)) {
          unknownCount += 1;
        } else if (
          isTaskTerminalOrRunning(otherTask) ||
          other.status === "done" ||
          other.status === "merged" ||
          other.status === "running"
        ) {
          preservedCount += 1;
        }
      }
      inFlightBatchesRef.current.add(batch.batchId);
      resumeSingleTask.mutate({
        scopeProjectId: projectId,
        batchId: batch.batchId,
        targetSessionId: sessionId,
        taskId: matchedTask.id,
        preservedCount,
        unknownCount,
      });
      return;
    }
    handleRetry(batch, [slice.ref]);
  };

  const loadErrorNotice = refreshFailed ? (
    <p role="alert" data-testid="swarm-load-error" className="px-4 text-sm text-destructive">
      {t("role.swarmLoadError")}
    </p>
  ) : null;

  const workTasksErrorNotice = workTasksLoadFailed ? (
    <p
      role="alert"
      data-testid="swarm-work-tasks-load-error"
      className="px-4 text-sm text-destructive"
    >
      작업 목록 정본을 불러오지 못해 스웜 실행·재시도를 잠갔어요. 새로고침 후 다시 확인하세요.
    </p>
  ) : null;

  if (refreshFailed && !reconciledData) return loadErrorNotice;

  const visibleBatches = (reconciledData?.batches ?? []).filter((batch) =>
    VISIBLE_BATCH_STATES.has(batch.state),
  );
  if (!visibleBatches.length) return loadErrorNotice;

  return (
    <section
      className="mx-auto max-h-72 w-full max-w-[46rem] overflow-auto px-4"
      data-testid="swarm-batches-panel"
    >
      {loadErrorNotice}
      {workTasksErrorNotice}
      {visibleBatches.map((batch) => {
        const meta = batchMeta(batch.state);
        const isProposed = batch.state === "proposed";
        const unknownCount = unknownSliceCount(batch, sharedTasks);
        const scopeReason = isProposed
          ? null
          : scopeWarningReason(batch, t("role.swarmScopeConflictFallback"));
        const bulkRetryRefs = isProposed ? [] : knownFailedRetryRefs(batch, sharedTasks);

        return (
          <article
            key={batch.planSha + batch.batchId}
            data-testid={`swarm-batch-${batch.batchId}`}
            data-batch-state={batch.state}
            className="mb-2 space-y-2.5 rounded-[var(--r-xl)] border border-line bg-s1 p-3 text-sm text-fg"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="font-semibold">{t(meta.titleKey)}</h3>
                <Badge tone={meta.tone} data-testid={`swarm-batch-state-${batch.batchId}`}>
                  {t(meta.badgeKey)}
                </Badge>
              </div>
              {(!isProposed || refreshFailed || workTasksLoadFailed) && (
                <Button
                  size="xs"
                  variant="ghost"
                  data-testid="swarm-batch-refresh"
                  disabled={batchesQuery.isFetching || workTasksQuery.isFetching}
                  onClick={() => {
                    void batchesQuery.refetch();
                    if (sessionId && workTasksEnabled) void workTasksQuery.refetch();
                  }}
                >
                  <RotateCcw
                    className={
                      batchesQuery.isFetching || workTasksQuery.isFetching
                        ? "animate-spin"
                        : undefined
                    }
                  />
                  {t("role.swarmRefresh")}
                </Button>
              )}
            </div>

            {unknownCount > 0 && (
              <Well tone="needs" role="status" data-testid="swarm-unknown-notice">
                <p className="text-xs text-fg">
                  {t("role.swarmUnknownNotice", { count: unknownCount })}
                </p>
              </Well>
            )}

            {scopeReason && (
              <Well tone="refusal" role="alert" data-testid="swarm-scope-notice">
                <p className="text-xs text-fg">
                  {t("role.swarmScopeNotice", { reason: scopeReason })}
                </p>
              </Well>
            )}

            <ul className="space-y-2">
              {batch.slices.map((slice) => {
                const matchedTask = matchWorkTaskForSlice(sharedTasks, batch.batchId, slice);
                const sharedMeta = matchedTask
                  ? workTaskStatusMeta(matchedTask.status, matchedTask.reason)
                  : null;
                const statusMeta = sliceStatusMeta(slice.status);
                const displayedLabel = sharedMeta ? sharedMeta.labelKo : t(statusMeta.labelKey);
                const displayedTone: DsStatusTone = sharedMeta ? sharedMeta.tone : statusMeta.tone;
                const sliceIsUnknown = isSliceEffectivelyUnknown(slice, matchedTask);
                const sliceCanRetry = !isProposed && isSliceRetryAllowed(slice, matchedTask);

                return (
                  <li
                    key={slice.ref}
                    data-testid={`swarm-slice-${slice.ref}`}
                    data-slice-status={
                      sliceIsUnknown
                        ? slice.status
                        : matchedTask
                          ? matchedTask.status
                          : slice.status
                    }
                    data-slice-state={slice.state}
                    className="space-y-1 break-words rounded-[var(--r-md)] border border-line bg-s2/50 p-2"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <strong>{slice.ref}</strong>
                        <span className="text-xs text-fg3">
                          {slice.provider} / {slice.model} {slice.effort}
                        </span>
                        {!isProposed && (
                          <Badge
                            tone={displayedTone}
                            data-testid={`swarm-slice-status-${slice.ref}`}
                          >
                            {displayedLabel}
                          </Badge>
                        )}
                        {slice.attemptCount > 1 && (
                          <Badge tone="idle" plain>
                            {t("role.swarmAttempt", { count: slice.attemptCount })}
                          </Badge>
                        )}
                      </div>
                      {sliceCanRetry && (
                        <Button
                          size="xs"
                          variant="outline"
                          data-testid={`swarm-slice-retry-${slice.ref}`}
                          aria-label={`${t("role.swarmRetrySlice")} ${slice.ref}`}
                          disabled={isBusy || actionLocked}
                          onClick={() => handleRetrySingleSlice(batch, slice, matchedTask)}
                        >
                          {t("role.swarmRetrySlice")}
                        </Button>
                      )}
                    </div>

                    {!isProposed && slice.afRunId && (
                      <div
                        data-testid={`swarm-slice-run-id-${slice.ref}`}
                        className="font-mono text-xs text-fg3"
                      >
                        {t("role.swarmRunId")}: {slice.afRunId}
                      </div>
                    )}

                    {!isProposed && !slice.afRunId && (
                      <div
                        data-testid={`swarm-slice-id-${slice.ref}`}
                        className="font-mono text-xs text-fg3"
                      >
                        {t("role.swarmSliceId")}: {slice.sliceId}
                      </div>
                    )}

                    <p className="whitespace-pre-wrap">
                      {slice.task ?? t("role.swarmMissingTask")}
                    </p>
                    <PlanWorkflow sliceRef={slice.ref} workflow={slice.composition} />
                    <div className="font-mono text-xs text-fg3">{slice.ownedPaths.join(", ")}</div>
                    <code className="font-mono text-xs">{slice.acceptanceCommand}</code>

                    {!isProposed && sliceIsUnknown && (
                      <p
                        data-testid={`swarm-slice-unknown-hint-${slice.ref}`}
                        className="text-xs text-fg3"
                      >
                        {t(
                          sliceCanRetry
                            ? "role.swarmUnknownRetryHint"
                            : "role.swarmUnknownLockedHint",
                        )}
                      </p>
                    )}
                  </li>
                );
              })}
            </ul>

            {isProposed && revisingBatchId === batch.batchId && (
              <SwarmReviseForm
                key={batch.planSha}
                batch={batch}
                disabled={isBusy || actionLocked}
                onSave={(slices) => handleRevise(batch, slices)}
                onClose={() => setRevisingBatchId(null)}
              />
            )}

            {isProposed &&
              batch.warnings?.map((warning) => (
                <Well
                  key={warning.message}
                  tone="needs"
                  role="status"
                  className="space-y-2"
                  data-testid={`swarm-batch-warning-${warning.code}`}
                >
                  <p className="break-words text-xs text-fg">{warning.message}</p>
                  <UnblockLink unblock={warning.unblock} projectId={projectId} />
                </Well>
              ))}

            {isProposed && revisingBatchId !== batch.batchId && (
              <div className="flex flex-wrap gap-2">
                <Button
                  size="sm"
                  variant="ghost"
                  data-testid="swarm-batch-revise"
                  disabled={isBusy || actionLocked}
                  onClick={() => setRevisingBatchId(batch.batchId)}
                >
                  {t("role.swarmRevise")}
                </Button>
                {(["approve", "reject"] as const).map((action) => (
                  <Button
                    key={action}
                    size="sm"
                    variant={action === "approve" ? "default" : "outline"}
                    data-testid={
                      action === "approve" ? "swarm-batch-approve" : "swarm-batch-reject"
                    }
                    disabled={
                      isBusy ||
                      actionLocked ||
                      (action === "approve" && batch.slices.some((s) => !s.task))
                    }
                    onClick={() => handleDecide(batch, action)}
                  >
                    {t(action === "approve" ? "role.swarmApprove" : "role.swarmReject")}
                  </Button>
                ))}
              </div>
            )}

            {bulkRetryRefs.length > 0 && (
              <div className="flex flex-wrap gap-2">
                <Button
                  size="sm"
                  variant="default"
                  data-testid="swarm-batch-retry-failed"
                  disabled={isBusy || actionLocked}
                  onClick={() => handleRetry(batch, bulkRetryRefs)}
                >
                  {t("role.swarmRetryFailed")}
                </Button>
              </div>
            )}
          </article>
        );
      })}
    </section>
  );
}
