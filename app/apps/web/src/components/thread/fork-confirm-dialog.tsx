import type {
  ForkPreviewBaseCommitKind,
  ForkPreviewBusyRule,
  ForkPreviewIngress,
  ForkPreviewResponse,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { cn } from "cn";
import { AlertTriangle, Info, Loader2 } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { toast } from "sonner";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { isClientDisconnected, offlineActionErrorMessage } from "@/lib/offline-guard";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";

type FailureKind =
  | "none"
  | "running"
  | "changed"
  | "confirm_unknown"
  | "unsupported"
  | "forbidden"
  | "connection_changed"
  | "lookup_failed";

type Translate = (key: MessageKey, params?: Record<string, string | number>) => string;

const INGRESS_KEY: Record<ForkPreviewIngress, MessageKey> = {
  local: "thread.forkConfirm.ingress.local",
  "ssh-attach": "thread.forkConfirm.ingress.ssh-attach",
  "tailscale-remote": "thread.forkConfirm.ingress.tailscale-remote",
  "encrypted-remote": "thread.forkConfirm.ingress.encrypted-remote",
};

const BUSY_RULE_KEY: Record<ForkPreviewBusyRule, MessageKey> = {
  skip_lease_branch_head: "thread.forkConfirm.busySkipLease",
  wait_for_lease_detached_or_unavailable: "thread.forkConfirm.busyWaitDetached",
  wait_for_lease: "thread.forkConfirm.busyWait",
};

const COMMIT_KIND_KEY: Record<ForkPreviewBaseCommitKind, MessageKey> = {
  head: "thread.forkConfirm.commitKind.head",
  busy_branch_head: "thread.forkConfirm.commitKind.busy_branch_head",
  checkpoint_restore_on_head: "thread.forkConfirm.commitKind.checkpoint_restore_on_head",
  checkpoint_restore_on_busy_branch_head:
    "thread.forkConfirm.commitKind.checkpoint_restore_on_busy_branch_head",
};

const ERROR_MESSAGE_KEY: Record<string, MessageKey> = {
  stale_observation: "thread.forkConfirm.error.stateChanged",
  host_boot_hold: "thread.forkConfirm.error.bootHold",
  session_archived: "thread.forkConfirm.error.archived",
  project_archived: "thread.forkConfirm.error.archived",
  worktree_retiring: "thread.forkConfirm.error.retiring",
  workspace_lease_timeout: "thread.forkConfirm.error.leaseTimeout",
  fork_unsupported: "thread.forkConfirm.error.unsupported",
  worktree_identity_mismatch: "thread.forkError.identity",
  worktree_setup_failed: "thread.forkError.setup",
  checkpoint_not_found: "thread.forkError.checkpoint",
};

const FAILURE_NOTE_KEY: Record<
  Exclude<FailureKind, "none">,
  { title: MessageKey; sub: MessageKey; preferDetail?: boolean }
> = {
  unsupported: {
    title: "thread.forkConfirm.noteUnsupportedTitle",
    sub: "thread.forkConfirm.noteUnsupportedSub",
  },
  forbidden: {
    title: "thread.forkConfirm.noteForbiddenTitle",
    sub: "thread.forkConfirm.noteForbiddenSub",
    preferDetail: true,
  },
  running: {
    title: "thread.forkConfirm.noteRunningTitle",
    sub: "thread.forkConfirm.noteRunningSub",
  },
  changed: {
    title: "thread.forkConfirm.noteChangedTitle",
    sub: "thread.forkConfirm.noteChangedSub",
    preferDetail: true,
  },
  confirm_unknown: {
    title: "thread.forkConfirm.noteConfirmUnknownTitle",
    sub: "thread.forkConfirm.noteConfirmUnknownSub",
  },
  connection_changed: {
    title: "thread.forkConfirm.error.connectionChanged",
    sub: "thread.forkConfirm.noteChangedSub",
  },
  lookup_failed: {
    title: "thread.forkConfirm.noteLookupFailedTitle",
    sub: "thread.forkConfirm.noteLookupFailedSub",
    preferDetail: true,
  },
};

function isUncertainConfirmError(error: unknown): boolean {
  if (!(error instanceof ApiRequestError)) return true;
  if (error.status === 0 || error.status === 408 || error.code === "network") return true;
  if (error.status === 501) return false;
  return error.status >= 500;
}

function classifyFailure(error: unknown): FailureKind {
  if (!(error instanceof ApiRequestError)) return "lookup_failed";
  if (
    error.status === 405 ||
    error.status === 501 ||
    error.code === "method_not_allowed" ||
    error.code === "capability_unavailable" ||
    (error.status === 404 && (!error.code || error.code === "not_found"))
  ) {
    return "unsupported";
  }
  if (error.status === 403 || error.code === "forbidden" || error.code === "owner_required") {
    return "forbidden";
  }
  if (error.code === "turn_running") return "running";
  if (error.code === "stale_observation") return "changed";
  return "lookup_failed";
}

function formatErrorDetail(error: unknown, t: Translate): string | null {
  if (error instanceof ApiRequestError && error.code) {
    const key = ERROR_MESSAGE_KEY[error.code];
    if (key) return t(key);
  }
  return null;
}

function resolveNoteCopy(
  failureKind: FailureKind,
  preview: ForkPreviewResponse | undefined,
  errorDetail: string | null,
  t: Translate,
): { title: string; sub: string } {
  if (failureKind !== "none") {
    const spec = FAILURE_NOTE_KEY[failureKind];
    return {
      title: t(spec.title),
      sub: spec.preferDetail && errorDetail ? errorDetail : t(spec.sub),
    };
  }
  if (preview?.source.busy && preview.source.busyRule === "skip_lease_branch_head") {
    return {
      title: t("thread.forkConfirm.noteBusyTurnTitle"),
      sub: t("thread.forkConfirm.noteBusyTurnSub"),
    };
  }
  if (preview?.uncommitted.status === "excluded_checkpoint_restore") {
    return { title: t("thread.forkConfirm.noteTurnTitle"), sub: t("thread.forkConfirm.noteTurnSub") };
  }
  if (preview?.uncommitted.status === "included") {
    return {
      title: t("thread.forkConfirm.noteUncommittedTitle", {
        count: preview.uncommitted.totalCount ?? 0,
      }),
      sub: t("thread.forkConfirm.noteUncommittedSub"),
    };
  }
  if (preview?.upstream.differs) {
    return {
      title: t("thread.forkConfirm.noteRemoteDiffTitle"),
      sub: t("thread.forkConfirm.noteRemoteDiffSub"),
    };
  }
  if (preview && (preview.upstream.status === "unknown" || preview.uncommitted.status === "unknown")) {
    return {
      title: t("thread.forkConfirm.notePartialUnknownTitle"),
      sub: t("thread.forkConfirm.notePartialUnknownSub"),
    };
  }
  return { title: t("thread.forkConfirm.noteCleanTitle"), sub: t("thread.forkConfirm.noteCleanSub") };
}

function resolveTitle(failureKind: FailureKind, turnId: string | null, t: Translate): string {
  if (failureKind === "unsupported") return t("thread.forkConfirm.titleUnsupported");
  if (failureKind === "confirm_unknown") return t("thread.forkConfirm.titleConfirmUnknown");
  if (failureKind === "running") return t("thread.forkConfirm.titleBlocked");
  if (failureKind === "changed" || failureKind === "connection_changed") {
    return t("thread.forkConfirm.titleChanged");
  }
  if (failureKind === "lookup_failed" || failureKind === "forbidden") {
    return t("thread.forkConfirm.titleFailed");
  }
  return t(turnId ? "thread.forkConfirm.titleTurn" : "thread.forkConfirm.title");
}

function shortCommit(sha: string | null | undefined): string {
  return sha ? sha.slice(0, 7) : "";
}

function formatConnectionScopeKey(s: ReturnType<typeof useConnectionStore.getState>): string {
  const scope = s.draftScope?.accountScope ?? s.accountScope ?? "";
  return `${s.auth}|${s.connectionPeriod}|${s.draftScope?.origin ?? ""}|${s.draftScope?.hostEnvironmentId ?? ""}|${scope}|${s.hostInstanceId ?? ""}|${s.viewOnly ? "ro" : "rw"}|${s.disconnected ? "off" : "on"}`;
}

function useConnectionScopeKey(): string {
  return useConnectionStore(formatConnectionScopeKey);
}

export function ForkConfirmDialog() {
  const target = useUiStore((s) => s.forkConfirm);
  const setForkConfirm = useUiStore((s) => s.setForkConfirm);
  const confirmingRef = useRef(false);
  const handleClose = useCallback(() => {
    if (!confirmingRef.current) setForkConfirm(null);
  }, [setForkConfirm]);
  if (!target) return null;
  return (
    <ForkConfirmSession
      key={`${target.sessionId}:${target.turnId ?? ""}`}
      sessionId={target.sessionId}
      turnId={target.turnId}
      confirmingRef={confirmingRef}
      onClose={handleClose}
    />
  );
}

function ForkConfirmSession({
  sessionId,
  turnId,
  confirmingRef,
  onClose,
}: {
  readonly sessionId: string;
  readonly turnId: string | null;
  readonly confirmingRef: { current: boolean };
  readonly onClose: () => void;
}) {
  const [attempt, setAttempt] = useState(0);
  const connectionScopeKey = useConnectionScopeKey();
  return (
    <ForkConfirmAttempt
      key={`${sessionId}:${turnId ?? ""}:${attempt}`}
      sessionId={sessionId}
      turnId={turnId}
      attempt={attempt}
      connectionScopeKey={connectionScopeKey}
      confirmingRef={confirmingRef}
      onRecheck={() => setAttempt((n) => n + 1)}
      onClose={onClose}
    />
  );
}

function ForkConfirmAttempt({
  sessionId,
  turnId,
  attempt,
  connectionScopeKey,
  confirmingRef,
  onRecheck,
  onClose,
}: {
  readonly sessionId: string;
  readonly turnId: string | null;
  readonly attempt: number;
  readonly connectionScopeKey: string;
  readonly confirmingRef: { current: boolean };
  readonly onRecheck: () => void;
  readonly onClose: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { t } = useI18n();
  const [initialScope] = useState(connectionScopeKey);
  const [connectionStale, setConnectionStale] = useState(false);
  const [confirmSubmitted, setConfirmSubmitted] = useState(false);
  const [confirmOutcome, setConfirmOutcome] = useState<"none" | "unknown" | "rejected">("none");
  const [submitError, setSubmitError] = useState<unknown>(null);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const queryKey = ["fork-preview", sessionId, turnId ?? "", initialScope, attempt] as const;
  const connectionChanged = connectionStale || connectionScopeKey !== initialScope;

  const clearPreview = () => {
    void queryClient.cancelQueries({ queryKey });
    queryClient.removeQueries({ queryKey });
  };

  const previewQuery = useQuery({
    queryKey,
    queryFn: ({ signal }) =>
      client.previewFork(sessionId, turnId ? { turnId } : undefined, { signal }),
    enabled:
      !connectionChanged && !viewOnly && !disconnected && !confirmSubmitted && !submitError,
    retry: false,
    gcTime: 0,
    staleTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });

  const confirmMutation = useMutation({
    mutationFn: (previewToken: string) =>
      client.confirmFork(sessionId, { previewToken, ...(turnId ? { turnId } : {}) }),
    retry: false,
    onMutate: () => {
      return { toastId: toast.loading(t("thread.forking")) };
    },
    onSuccess: (res, _token, context) => {
      clearPreview();
      confirmingRef.current = false;
      toast.success(t("thread.forked"), {
        id: context?.toastId,
        description: t(turnId ? "thread.forkedFromTurn" : "thread.forkedNow"),
      });
      onClose();
      void navigate({ to: "/sessions/$sessionId", params: { sessionId: res.sessionId } });
    },
    onError: (err, _token, context) => {
      if (context?.toastId !== undefined) toast.dismiss(context.toastId);
      clearPreview();
      confirmingRef.current = false;
      setConfirmOutcome(isUncertainConfirmError(err) ? "unknown" : "rejected");
      setSubmitError(err);
    },
  });

  const confirmUnknown =
    confirmOutcome === "unknown" ||
    (confirmSubmitted && confirmOutcome !== "rejected" && connectionChanged);
  const preview =
    !connectionChanged && !confirmUnknown && !submitError && !previewQuery.isError
      ? previewQuery.data
      : undefined;
  const activeError =
    submitError ??
    previewQuery.error ??
    (viewOnly ? new ApiRequestError(403, "forbidden", VIEW_ONLY_CHANGE_REASON) : null) ??
    (disconnected ? new Error(offlineActionErrorMessage()) : null);
  const failureKind: FailureKind = confirmUnknown
    ? "confirm_unknown"
    : connectionChanged
      ? "connection_changed"
      : activeError
        ? classifyFailure(activeError)
        : "none";
  const loading = previewQuery.isFetching && failureKind === "none" && !preview;
  const confirming = confirmMutation.isPending;

  const handleClose = () => {
    if (confirmingRef.current) return;
    clearPreview();
    onClose();
  };
  const handleRecheck = () => {
    if (confirmingRef.current || confirmUnknown) return;
    clearPreview();
    onRecheck();
  };
  const handleConfirm = () => {
    if (confirmingRef.current || confirmSubmitted || !preview || loading || failureKind !== "none") {
      return;
    }
    const latestConnection = useConnectionStore.getState();
    if (latestConnection.viewOnly) {
      clearPreview();
      setSubmitError(new ApiRequestError(403, "forbidden", VIEW_ONLY_CHANGE_REASON));
      return;
    }
    if (isClientDisconnected()) {
      clearPreview();
      setSubmitError(new Error(offlineActionErrorMessage()));
      return;
    }
    if (formatConnectionScopeKey(latestConnection) !== initialScope) {
      clearPreview();
      setConnectionStale(true);
      return;
    }
    confirmingRef.current = true;
    setConfirmSubmitted(true);
    confirmMutation.mutate(preview.previewToken);
  };

  const unknownText = t("thread.forkConfirm.unknown");
  const note = resolveNoteCopy(failureKind, preview, formatErrorDetail(activeError, t), t);
  const noteIsBad = failureKind !== "none";
  const showRecheck =
    !loading &&
    !confirming &&
    failureKind !== "none" &&
    failureKind !== "confirm_unknown" &&
    failureKind !== "unsupported" &&
    failureKind !== "forbidden";
  const secondaryLabel = t(
    failureKind === "running" ||
      failureKind === "confirm_unknown" ||
      failureKind === "unsupported" ||
      failureKind === "forbidden"
      ? "thread.forkConfirm.close"
      : "thread.forkConfirm.cancel",
  );
  const upstreamText = !preview
    ? unknownText
    : preview.upstream.status === "compared"
      ? t("thread.forkConfirm.upstreamCompared", {
          ref: preview.upstream.refName ?? unknownText,
          ahead: preview.upstream.ahead ?? 0,
          behind: preview.upstream.behind ?? 0,
        })
      : preview.upstream.status === "no_upstream"
        ? t("thread.forkConfirm.upstreamNone")
        : unknownText;
  const uncommittedText = !preview
    ? unknownText
    : preview.uncommitted.status === "included"
      ? t("thread.forkConfirm.uncommittedIncluded", {
          total: preview.uncommitted.totalCount ?? 0,
          modified: preview.uncommitted.modifiedCount ?? 0,
          untracked: preview.uncommitted.untrackedCount ?? 0,
          deleted: preview.uncommitted.deletedCount ?? 0,
        })
      : preview.uncommitted.status === "none"
        ? t("thread.forkConfirm.uncommittedNone")
        : preview.uncommitted.status === "excluded_checkpoint_restore"
          ? t("thread.forkConfirm.uncommittedExcluded")
          : unknownText;

  return (
    <ActionSheetDialog
      open
      onOpenChange={(next) => !next && handleClose()}
      title={resolveTitle(failureKind, turnId, t)}
      testId="fork-confirm-dialog"
      footer={
        <>
          <Button
            type="button"
            variant="outline"
            disabled={confirming}
            data-testid="fork-cancel-btn"
            onClick={handleClose}
          >
            {secondaryLabel}
          </Button>
          {showRecheck ? (
            <Button type="button" data-testid="fork-recheck-btn" onClick={handleRecheck}>
              {t("thread.forkConfirm.recheck")}
            </Button>
          ) : failureKind !== "confirm_unknown" &&
            failureKind !== "unsupported" &&
            failureKind !== "forbidden" ? (
            <Button
              type="button"
              disabled={!preview || loading || confirming || failureKind !== "none"}
              data-testid="fork-confirm-btn"
              onClick={handleConfirm}
            >
              {confirming ? (
                <>
                  <Loader2 className="size-3.5 animate-spin" />
                  {t("thread.forkConfirm.confirming")}
                </>
              ) : (
                t("thread.forkConfirm.confirm")
              )}
            </Button>
          ) : null}
        </>
      }
    >
      {loading ? (
        <div
          role="status"
          data-testid="fork-confirm-loading"
          className="flex items-center gap-[var(--s3u)] rounded-[var(--r-lg)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-[length:var(--t-xs)] text-[var(--fg2)]"
        >
          <Loader2 className="size-4 shrink-0 animate-spin text-[var(--fg3)]" />
          <span>{t("thread.forkConfirm.loading")}</span>
        </div>
      ) : (
        <div
          role={noteIsBad ? "alert" : "status"}
          data-testid="fork-confirm-note"
          className={cn(
            "flex items-start gap-[var(--s3u)] rounded-[var(--r-lg)] px-[var(--s4u)] py-[var(--s3u)]",
            noteIsBad ? "bg-[var(--ambs)] text-[var(--amb)]" : "bg-[var(--s2)] text-[var(--fg)]",
          )}
        >
          {noteIsBad ? (
            <AlertTriangle className="mt-0.5 size-4 shrink-0" />
          ) : (
            <Info className="mt-0.5 size-4 shrink-0 text-[var(--fg3)]" />
          )}
          <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1u)]">
            <p className="text-[length:var(--t-sm)] font-medium leading-snug">{note.title}</p>
            <p className="text-[length:var(--t-xs)] leading-relaxed text-[var(--fg2)]">{note.sub}</p>
          </div>
        </div>
      )}
      <div className="rounded-[var(--r-lg)] bg-[var(--s1)] px-[var(--s4u)] py-[var(--s3u)]">
        <dl className="grid grid-cols-[minmax(6.5rem,auto)_minmax(0,1fr)] gap-x-[var(--s4u)] gap-y-[var(--s2_5u)] text-[length:var(--t-xs)] max-sm:grid-cols-1 max-sm:gap-y-[var(--s1u)]">
          <FactRow
            label={t("thread.forkConfirm.rowServer")}
            value={
              preview
                ? `${t(INGRESS_KEY[preview.server.ingress])} · ${preview.server.environmentId}`
                : unknownText
            }
            warn={!preview}
          />
          {preview?.source.busy ? (
            <FactRow
              label={t("thread.forkConfirm.rowFolderState")}
              value={t(BUSY_RULE_KEY[preview.source.busyRule])}
              warn={preview.source.busyRule !== "skip_lease_branch_head"}
            />
          ) : null}
          <FactRow
            label={t("thread.forkConfirm.rowSourceFolder")}
            value={preview ? preview.source.worktreePath : unknownText}
            mono={Boolean(preview)}
            warn={!preview}
          />
          <FactRow
            label={t("thread.forkConfirm.rowTargetFolder")}
            value={preview ? preview.target.worktreePath : unknownText}
            mono={Boolean(preview)}
            warn={!preview}
          />
          <FactRow
            label={t("thread.forkConfirm.rowTargetBranch")}
            value={preview ? preview.target.branch : unknownText}
            mono={Boolean(preview)}
            warn={!preview}
          />
          <FactRow
            label={t("thread.forkConfirm.rowBaseCommit")}
            value={
              preview
                ? `${shortCommit(preview.target.baseCommit)} · ${preview.source.branch}`
                : unknownText
            }
            sub={preview ? t(COMMIT_KIND_KEY[preview.target.baseCommitKind]) : undefined}
            title={preview?.target.baseCommit}
            mono={Boolean(preview)}
            warn={!preview}
          />
          {preview?.source.turnId ? (
            <FactRow
              label={t("thread.forkConfirm.rowCheckpoint")}
              value={
                preview.source.checkpointCommit
                  ? shortCommit(preview.source.checkpointCommit)
                  : unknownText
              }
              sub={
                preview.source.checkpointIndex !== null
                  ? t("thread.forkConfirm.checkpointIndex", {
                      index: preview.source.checkpointIndex,
                    })
                  : undefined
              }
              title={preview.source.checkpointCommit ?? undefined}
              mono={Boolean(preview.source.checkpointCommit)}
              warn={!preview.source.checkpointCommit}
            />
          ) : null}
          <FactRow
            label={t("thread.forkConfirm.rowUpstream")}
            value={upstreamText}
            sub={preview ? t("thread.forkConfirm.upstreamSub") : undefined}
            warn={!preview || preview.upstream.status === "unknown"}
          />
          <FactRow
            label={t("thread.forkConfirm.rowUncommitted")}
            value={uncommittedText}
            sub={
              preview?.uncommitted.status === "excluded_checkpoint_restore"
                ? t("thread.forkConfirm.uncommittedExcludedSub")
                : preview?.uncommitted.status === "included"
                  ? t("thread.forkConfirm.uncommittedSub")
                  : undefined
            }
            warn={!preview || preview.uncommitted.status === "unknown"}
          />
        </dl>
      </div>
      <p className="text-[length:var(--t-xs)] leading-relaxed text-[var(--fg3)]">
        {t(
          failureKind === "confirm_unknown"
            ? "thread.forkConfirm.captionUnknown"
            : "thread.forkConfirm.caption",
        )}
      </p>
    </ActionSheetDialog>
  );
}

function FactRow({
  label,
  value,
  sub,
  title,
  mono = false,
  warn = false,
}: {
  readonly label: string;
  readonly value: string;
  readonly sub?: string;
  readonly title?: string;
  readonly mono?: boolean;
  readonly warn?: boolean;
}) {
  return (
    <>
      <dt className="shrink-0 text-[var(--fg3)] max-sm:mt-[var(--s1_5u)] max-sm:first:mt-0">
        {label}
      </dt>
      <dd
        title={title}
        className={cn(
          "min-w-0 break-all text-right max-sm:text-left",
          mono && "font-mono text-[length:var(--t-2xs)]",
          warn ? "text-[var(--amb)]" : "text-[var(--fg)]",
        )}
      >
        <span>{value}</span>
        {sub ? (
          <span className="mt-[var(--s0_5u)] block font-sans text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {sub}
          </span>
        ) : null}
      </dd>
    </>
  );
}
