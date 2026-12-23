import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCcw } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { Badge, Button, type DsStatusTone, Well } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type {
  RevisedSwarmSlice,
  SwarmBatchDetail,
  SwarmBatchSliceDetail,
  SwarmBatchSliceStatus,
  SwarmBatchState,
} from "@/lib/api/feature-apis";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import {
  getSwarmBatchSyncEpoch,
  reconcileSwarmBatchList,
  reconcileSwarmBatchListReadOnly,
  settleSwarmBatchesRefresh,
  swarmBatchesQueryKey,
} from "@/lib/swarm-batch-events";
import { cn } from "@/lib/utils";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import { PlanEdited, PlanEditForm, type SliceDraft, toDraft } from "./plan-edit";
import {
  PlanWorkflow,
  planRefusalToast,
  type ShownWorkflows,
  shownWorkflows,
} from "./plan-workflow";

const CARD_CLASS =
  "mb-2 space-y-2.5 rounded-[var(--r-xl)] border border-line bg-s1 p-3 text-sm text-fg";

interface PlanEdit {
  readonly planSha: string;
  readonly drafts: readonly SliceDraft[] | null;
}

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

function knownFailedRetryRefs(batch: SwarmBatchDetail): string[] {
  return batch.slices
    .filter(isKnownFailedRetryable)
    .map((slice) => slice.ref.trim())
    .filter((ref) => ref.length > 0);
}

function unknownSliceCount(batch: SwarmBatchDetail): number {
  const fromSlices = batch.slices.filter(isUnknownSlice).length;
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

export function SwarmApproval({ projectId, updatedAt }: { projectId: string; updatedAt: string }) {
  const { lang, t } = useI18n();
  const { orchestration } = useClient();
  const cache = useQueryClient();
  const inFlightBatchesRef = useRef<Set<string>>(new Set());
  const actionLocked = useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal");
  const [edits, setEdits] = useState<ReadonlyMap<string, PlanEdit>>(new Map());
  const setEdit = (batchId: string, edit: PlanEdit | null) =>
    setEdits((current) => {
      const next = new Map(current);
      if (edit) next.set(batchId, edit);
      else next.delete(batchId);
      return next;
    });

  const batchesQuery = useQuery({
    queryKey: swarmBatchesQueryKey(projectId, updatedAt),
    queryFn: async ({ signal }) => {
      const readEpoch = getSwarmBatchSyncEpoch(cache, projectId);
      const response = await orchestration.listBatches(projectId, { state: "all" });
      if (signal.aborted) {
        throw new DOMException("Swarm batch query cancelled", "AbortError");
      }
      return reconcileSwarmBatchList(cache, projectId, response, readEpoch);
    },
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[1] === projectId && previous
        ? reconcileSwarmBatchListReadOnly(cache, projectId, previous)
        : undefined,
    retry: false,
  });

  const settleBatch = async (scopeProjectId: string, batchId: string) => {
    try {
      await settleSwarmBatchesRefresh(cache, scopeProjectId);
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
        toast.error(...planRefusalToast(result.dispatchError, t, started));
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
        toast.error(...planRefusalToast(result.dispatchError, t, summary));
        return;
      }
      toast.success(summary);
    },
    onError: (error) => toast.error(...planRefusalToast(error, t)),
    onSettled: (_data, _error, { scopeProjectId, batchId }) => settleBatch(scopeProjectId, batchId),
  });

  const revise = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      scopeProjectId,
      batchId,
      planSha,
      slices,
    }: {
      scopeProjectId: string;
      batchId: string;
      planSha: string;
      slices: readonly RevisedSwarmSlice[];
    }) => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      return orchestration.reviseBatch(scopeProjectId, batchId, planSha, slices);
    },
    onSuccess: ({ planSha }, { batchId }) => setEdit(batchId, { planSha, drafts: null }),
    onSettled: (_data, _error, { scopeProjectId, batchId }) => settleBatch(scopeProjectId, batchId),
  });

  const refreshFailed = batchesQuery.isError;
  const isBusy =
    decide.isPending ||
    retry.isPending ||
    revise.isPending ||
    batchesQuery.isFetching ||
    batchesQuery.isPlaceholderData ||
    refreshFailed;

  const canAct = () => !actionLocked && !isBusy && inFlightBatchesRef.current.size === 0;

  const handleDecide = (batch: SwarmBatchDetail, action: "approve" | "reject") => {
    if (!canAct()) return;
    const { batchId, planSha } = batch;
    const shown: ShownWorkflows = action === "approve" ? shownWorkflows(batch.slices) : [];
    inFlightBatchesRef.current.add(batchId);
    decide.mutate({ scopeProjectId: projectId, batchId, planSha, action, shown });
  };

  const handleRevise = async (
    batchId: string,
    planSha: string,
    slices: readonly RevisedSwarmSlice[],
  ) => {
    if (!canAct()) return;
    inFlightBatchesRef.current.add(batchId);
    await revise.mutateAsync({ scopeProjectId: projectId, batchId, planSha, slices });
  };

  const handleRetry = (batch: SwarmBatchDetail, sliceRefs: readonly string[]) => {
    const refs = sliceRefs.map((ref) => ref.trim());
    if (refs.length === 0 || refs.some((ref) => ref.length === 0)) return;
    const eligibleRefs = new Set(
      batch.slices.filter(isSliceRetryEligible).map((slice) => slice.ref.trim()),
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

  const loadErrorNotice = refreshFailed ? (
    <p role="alert" data-testid="swarm-load-error" className="px-4 text-sm text-destructive">
      {t("role.swarmLoadError")}
    </p>
  ) : null;

  const reconciledData = batchesQuery.data
    ? reconcileSwarmBatchListReadOnly(cache, projectId, batchesQuery.data)
    : undefined;

  if (refreshFailed && !reconciledData) return loadErrorNotice;

  const visibleBatches = (reconciledData?.batches ?? []).filter((batch) =>
    VISIBLE_BATCH_STATES.has(batch.state),
  );
  if (!visibleBatches.length) return loadErrorNotice;
  const formOpen = visibleBatches.some(
    (batch) => batch.state === "proposed" && edits.get(batch.batchId)?.drafts,
  );

  return (
    <section
      className={cn(
        "mx-auto w-full max-w-[46rem] overflow-auto px-4",
        formOpen ? "max-h-[50dvh]" : "max-h-72",
      )}
      data-testid="swarm-batches-panel"
    >
      {loadErrorNotice}
      {visibleBatches.map((batch) => {
        const meta = batchMeta(batch.state);
        const isProposed = batch.state === "proposed";
        const unknownCount = unknownSliceCount(batch);
        const scopeReason = isProposed
          ? null
          : scopeWarningReason(batch, t("role.swarmScopeConflictFallback"));
        const bulkRetryRefs = isProposed ? [] : knownFailedRetryRefs(batch);
        const edit = isProposed ? edits.get(batch.batchId) : undefined;
        const startEdit = () => {
          if (!canAct()) return;
          setEdit(batch.batchId, { planSha: batch.planSha, drafts: batch.slices.map(toDraft) });
        };
        const endEdit = () => setEdit(batch.batchId, null);

        if (edit) {
          return (
            <article
              key={batch.batchId}
              data-testid={`swarm-batch-${batch.batchId}`}
              data-batch-state={batch.state}
              className={CARD_CLASS}
            >
              {edit.drafts ? (
                <PlanEditForm
                  drafts={edit.drafts}
                  stale={batch.planSha !== edit.planSha}
                  locked={isBusy || actionLocked}
                  saving={revise.isPending && revise.variables.batchId === batch.batchId}
                  onChange={(drafts) => setEdit(batch.batchId, { ...edit, drafts })}
                  onSave={(slices) => handleRevise(batch.batchId, edit.planSha, slices)}
                  onClose={endEdit}
                />
              ) : (
                <PlanEdited locked={isBusy || actionLocked} onView={endEdit} onEdit={startEdit} />
              )}
            </article>
          );
        }

        return (
          <article
            key={batch.planSha + batch.batchId}
            data-testid={`swarm-batch-${batch.batchId}`}
            data-batch-state={batch.state}
            className={CARD_CLASS}
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="font-semibold">{t(meta.titleKey)}</h3>
                <Badge tone={meta.tone} data-testid={`swarm-batch-state-${batch.batchId}`}>
                  {t(meta.badgeKey)}
                </Badge>
              </div>
              {(!isProposed || refreshFailed) && (
                <Button
                  size="xs"
                  variant="ghost"
                  data-testid="swarm-batch-refresh"
                  disabled={batchesQuery.isFetching}
                  onClick={() => void batchesQuery.refetch()}
                >
                  <RotateCcw className={batchesQuery.isFetching ? "animate-spin" : undefined} />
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
                const statusMeta = sliceStatusMeta(slice.status);
                const sliceIsUnknown = isUnknownSlice(slice);
                const sliceCanRetry =
                  !isProposed && isSliceRetryEligible(slice) && slice.ref.trim().length > 0;

                return (
                  <li
                    key={slice.ref}
                    data-testid={`swarm-slice-${slice.ref}`}
                    data-slice-status={slice.status}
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
                            tone={statusMeta.tone}
                            data-testid={`swarm-slice-status-${slice.ref}`}
                          >
                            {t(statusMeta.labelKey)}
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
                          onClick={() => handleRetry(batch, [slice.ref])}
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
                          slice.retryable
                            ? "role.swarmUnknownRetryHint"
                            : "role.swarmUnknownLockedHint",
                        )}
                      </p>
                    )}
                  </li>
                );
              })}
            </ul>

            {isProposed && (
              <div className="flex flex-wrap gap-2">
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
                <Button
                  size="sm"
                  variant="outline"
                  data-testid="swarm-batch-edit"
                  disabled={isBusy || actionLocked}
                  onClick={startEdit}
                >
                  {t("role.swarmEdit")}
                </Button>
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
