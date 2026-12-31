import type {
  LimitNotification,
  LimitResume,
  LimitResumeChangeMode,
  LimitResumeMutationResponse,
} from "@codeden/contracts";
import { type QueryClient, useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, Bell, RefreshCw, Square } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
  hasArchiveServerSwitched,
} from "@/lib/api/http-orchestration";
import { useI18n } from "@/lib/i18n";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import { platform } from "@/lib/platform";
import { sessionRecordKey, snapshotKey } from "@/lib/queries";
import { limitResetLabel } from "@/lib/usage-limit";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";

type ReservationFeedbackKind =
  | "already_started"
  | "already_notified"
  | "not_pending"
  | "owner_required"
  | "action_failed";

interface ReservationFeedback {
  readonly sessionId: string;
  readonly latestTurnId: string;
  readonly serverGuard: ArchiveConnectionGuard;
  readonly kind: ReservationFeedbackKind;
  readonly detail?: string;
}

interface CapturedRequestScope {
  readonly sessionId: string;
  readonly latestTurnId: string;
  readonly failedTurnId: string;
  readonly serverGuard: ArchiveConnectionGuard;
  readonly mutationSeq: number;
}

const reservationMutationSeqByClient = new WeakMap<QueryClient, Map<string, number>>();

function nextReservationMutationSeq(queryClient: QueryClient, sessionId: string): number {
  let bySession = reservationMutationSeqByClient.get(queryClient);
  if (!bySession) {
    bySession = new Map();
    reservationMutationSeqByClient.set(queryClient, bySession);
  }
  const next = (bySession.get(sessionId) ?? 0) + 1;
  bySession.set(sessionId, next);
  return next;
}

function isLatestReservationMutation(
  queryClient: QueryClient,
  sessionId: string,
  seq: number,
): boolean {
  return reservationMutationSeqByClient.get(queryClient)?.get(sessionId) === seq;
}

function hasReservationServerSwitched(guard: ArchiveConnectionGuard): boolean {
  const conn = useConnectionStore.getState();
  if (guard.hostInstanceId === null) {
    if (conn.connectionPeriod !== guard.connectionPeriod) return true;
    const comparableGuard =
      conn.hostInstanceId !== null ? { ...guard, hostInstanceId: conn.hostInstanceId } : guard;
    return hasArchiveServerSwitched(comparableGuard);
  }
  return hasArchiveServerSwitched(guard);
}

function isCapturedScopeActive(
  view: { sessionId: string; latestTurnId: string } | null,
  captured: CapturedRequestScope,
): boolean {
  if (!view) return false;
  if (view.sessionId !== captured.sessionId || view.latestTurnId !== captured.latestTurnId) {
    return false;
  }
  return !hasReservationServerSwitched(captured.serverGuard);
}

function applyLimitReservationResponse(
  queryClient: QueryClient,
  response: LimitResumeMutationResponse,
  captured: CapturedRequestScope,
  allowCacheWrite: boolean,
): boolean {
  if (
    !response.ok ||
    response.sessionId !== captured.sessionId ||
    response.failedTurnId !== captured.failedTurnId
  ) {
    return false;
  }
  if (hasReservationServerSwitched(captured.serverGuard)) {
    return false;
  }
  if (!allowCacheWrite) {
    void queryClient.invalidateQueries({ queryKey: ["session", captured.sessionId] });
    return false;
  }
  const nextNotification =
    response.limitNotification !== undefined ? response.limitNotification : null;
  const expectedHostInstanceId =
    captured.serverGuard.hostInstanceId ?? useConnectionStore.getState().hostInstanceId;
  useTranscriptsStore
    .getState()
    .setSessionLimitViews(
      captured.sessionId,
      response.limitResume,
      nextNotification,
      expectedHostInstanceId,
    );
  queryClient.setQueriesData({ queryKey: ["session", captured.sessionId] }, (old: unknown) => {
    if (!old || typeof old !== "object" || !("session" in old)) return old;
    const record = old as { session?: Record<string, unknown> };
    if (!record.session || record.session.id !== captured.sessionId) return old;
    return {
      ...record,
      session: {
        ...record.session,
        limitResume: response.limitResume,
        limitNotification: nextNotification,
      },
    };
  });
  queryClient.setQueryData(sessionRecordKey(captured.sessionId), (old: unknown) => {
    if (!old || typeof old !== "object" || (old as { id?: unknown }).id !== captured.sessionId) {
      return old;
    }
    return {
      ...(old as Record<string, unknown>),
      limitResume: response.limitResume,
      limitNotification: nextNotification,
    };
  });
  void queryClient.invalidateQueries({ queryKey: ["session", captured.sessionId] });
  return true;
}

function classifyReservationError(error: unknown): ReservationFeedbackKind {
  if (error instanceof ApiRequestError) {
    if (error.code === "limit_resume_already_started") return "already_started";
    if (error.code === "limit_resume_already_notified") return "already_notified";
    if (error.code === "limit_resume_not_pending") return "not_pending";
    if (error.code === "owner_required") return "owner_required";
  }
  return "action_failed";
}

export function UsageLimitReservation({
  sessionId,
  latestTurnId,
  splitSupported,
  matchedResume,
  matchedNotification,
  resetsAt,
  accountLabel,
  isRunning,
  offline,
}: {
  sessionId: string;
  latestTurnId: string;
  splitSupported: boolean;
  matchedResume: LimitResume | null;
  matchedNotification: LimitNotification | null;
  resetsAt: string | null;
  accountLabel: string | null;
  isRunning: boolean;
  offline: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t, lang } = useI18n();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const currentView = useRef<{ sessionId: string; latestTurnId: string } | null>(null);
  const bindScope = useCallback(
    (node: HTMLDivElement | null) => {
      currentView.current = node ? { sessionId, latestTurnId } : null;
    },
    [sessionId, latestTurnId],
  );

  const [feedback, setFeedback] = useState<ReservationFeedback | null>(null);
  const activeFeedback =
    feedback &&
    feedback.sessionId === sessionId &&
    feedback.latestTurnId === latestTurnId &&
    (feedback.serverGuard.hostInstanceId !== null
      ? feedback.serverGuard.hostInstanceId === hostInstanceId
      : feedback.serverGuard.connectionPeriod === connectionPeriod) &&
    feedback.serverGuard.accountScope === accountScope &&
    !hasReservationServerSwitched(feedback.serverGuard)
      ? feedback
      : null;
  const notifDenied = splitSupported && platform.notificationPermission() === "denied";

  const canCancelApi = splitSupported && typeof client.cancelLimitResume === "function";
  const canChangeApi = splitSupported && typeof client.changeLimitResume === "function";

  const autoScheduled = matchedResume?.state === "scheduled" ? matchedResume : null;
  const autoRevision = autoScheduled?.revision;
  const notifyScheduled =
    splitSupported && matchedNotification?.state === "scheduled" ? matchedNotification : null;
  const notifyRevision = notifyScheduled?.revision;
  const notified =
    splitSupported && matchedNotification?.state === "notified" ? matchedNotification : null;
  const cancelled =
    (matchedResume?.state === "not_scheduled" && matchedResume.reason === "cancelled") ||
    (splitSupported &&
      matchedNotification?.state === "not_scheduled" &&
      matchedNotification.reason === "cancelled");
  const resetUnknown =
    !autoScheduled &&
    !notifyScheduled &&
    !notified &&
    ((matchedResume?.state === "not_scheduled" && matchedResume.reason === "reset_unknown") ||
      (splitSupported &&
        matchedNotification?.state === "not_scheduled" &&
        matchedNotification.reason === "reset_unknown") ||
      (matchedResume === null && matchedNotification === null && resetsAt === null));

  const captureScope = (failedTurnId: string, bumpSeq = true): CapturedRequestScope => {
    return {
      sessionId,
      latestTurnId,
      failedTurnId,
      serverGuard: captureArchiveConnectionGuard(),
      mutationSeq: bumpSeq ? nextReservationMutationSeq(queryClient, sessionId) : 0,
    };
  };

  const cancelMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (input: { failedTurnId: string; captured: CapturedRequestScope }) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      if (!client.cancelLimitResume) {
        throw new ApiRequestError(501, "capability_unavailable", t("limit.reservation.legacyNote"));
      }
      return client.cancelLimitResume(input.captured.sessionId, {
        failedTurnId: input.failedTurnId,
      });
    },
    onSuccess: (response, { captured }) => {
      const allowCacheWrite =
        isCapturedScopeActive(currentView.current, captured) &&
        isLatestReservationMutation(queryClient, captured.sessionId, captured.mutationSeq);
      const applied = applyLimitReservationResponse(
        queryClient,
        response,
        captured,
        allowCacheWrite,
      );
      if (!applied) return;
      if (!isCapturedScopeActive(currentView.current, captured)) return;
      const stillScheduled =
        response.limitResume?.state === "scheduled" ||
        response.limitNotification?.state === "scheduled";
      if (stillScheduled) {
        setFeedback({
          sessionId: captured.sessionId,
          latestTurnId: captured.latestTurnId,
          serverGuard: captured.serverGuard,
          kind: "action_failed",
        });
        return;
      }
      setFeedback(null);
      toast.success(t("limit.reservation.cancelledToast"));
    },
    onError: (error, { captured }) => {
      if (hasReservationServerSwitched(captured.serverGuard)) return;
      const isLatest = isLatestReservationMutation(
        queryClient,
        captured.sessionId,
        captured.mutationSeq,
      );
      const kind = classifyReservationError(error);
      if (
        isLatest &&
        (kind === "already_started" || kind === "already_notified" || kind === "not_pending")
      ) {
        void queryClient.invalidateQueries({ queryKey: ["session", captured.sessionId] });
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      }
      if (!isLatest || !isCapturedScopeActive(currentView.current, captured)) return;
      setFeedback({
        sessionId: captured.sessionId,
        latestTurnId: captured.latestTurnId,
        serverGuard: captured.serverGuard,
        kind,
        detail: error instanceof Error ? error.message : String(error),
      });
    },
  });

  const changeMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (input: {
      failedTurnId: string;
      mode: LimitResumeChangeMode;
      expectedRevision: string;
      captured: CapturedRequestScope;
    }) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      if (!client.changeLimitResume) {
        throw new ApiRequestError(501, "capability_unavailable", t("limit.reservation.legacyNote"));
      }
      return client.changeLimitResume(input.captured.sessionId, {
        failedTurnId: input.failedTurnId,
        mode: input.mode,
        expectedRevision: input.expectedRevision,
      });
    },
    onSuccess: (response, { mode, captured }) => {
      const allowCacheWrite =
        isCapturedScopeActive(currentView.current, captured) &&
        isLatestReservationMutation(queryClient, captured.sessionId, captured.mutationSeq);
      const applied = applyLimitReservationResponse(
        queryClient,
        response,
        captured,
        allowCacheWrite,
      );
      if (!applied) return;
      if (!isCapturedScopeActive(currentView.current, captured)) return;
      const matchedTarget =
        mode === "notify"
          ? response.limitNotification?.state === "scheduled" &&
            response.limitResume?.state !== "scheduled"
          : response.limitResume?.state === "scheduled";
      if (!matchedTarget) {
        setFeedback({
          sessionId: captured.sessionId,
          latestTurnId: captured.latestTurnId,
          serverGuard: captured.serverGuard,
          kind: "action_failed",
        });
        return;
      }
      setFeedback(null);
      toast.success(
        t(
          mode === "notify"
            ? "limit.reservation.changedToNotifyToast"
            : "limit.reservation.changedToAutoToast",
        ),
      );
    },
    onError: (error, { captured }) => {
      if (hasReservationServerSwitched(captured.serverGuard)) return;
      const isLatest = isLatestReservationMutation(
        queryClient,
        captured.sessionId,
        captured.mutationSeq,
      );
      const kind = classifyReservationError(error);
      if (
        isLatest &&
        (kind === "already_started" || kind === "already_notified" || kind === "not_pending")
      ) {
        void queryClient.invalidateQueries({ queryKey: ["session", captured.sessionId] });
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      }
      if (!isLatest || !isCapturedScopeActive(currentView.current, captured)) return;
      setFeedback({
        sessionId: captured.sessionId,
        latestTurnId: captured.latestTurnId,
        serverGuard: captured.serverGuard,
        kind,
        detail: error instanceof Error ? error.message : String(error),
      });
    },
  });

  const stopMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (captured: CapturedRequestScope) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      await client.interrupt(captured.sessionId);
    },
    onSuccess: (_data, captured) => {
      if (hasReservationServerSwitched(captured.serverGuard)) return;
      void queryClient.invalidateQueries({ queryKey: ["session", captured.sessionId] });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
    onError: (error, captured) => {
      if (hasReservationServerSwitched(captured.serverGuard)) return;
      if (!isCapturedScopeActive(currentView.current, captured)) return;
      toast.error(t("limit.reservation.stopTurnError"), {
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });

  const recheckStatus = () => {
    setFeedback(null);
    void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
  };

  const showAlreadyStarted =
    activeFeedback?.kind === "already_started" ||
    (isRunning && (Boolean(autoScheduled) || Boolean(notifyScheduled)));
  const showSchedule =
    Boolean(autoScheduled) ||
    Boolean(notifyScheduled) ||
    Boolean(notified) ||
    Boolean(cancelled) ||
    (splitSupported && (resetUnknown || showAlreadyStarted));

  if (!showSchedule && !notifDenied && !activeFeedback) {
    return null;
  }

  const rows: { label: string; value: string; testId?: string }[] = [];
  if (showAlreadyStarted && splitSupported) {
    rows.push({
      label: t("limit.reservation.statusLabel"),
      value: t("limit.reservation.statusRunning"),
      testId: "usage-limit-running-status",
    });
    if (accountLabel) {
      rows.push({ label: t("limit.reservation.accountLabel"), value: accountLabel });
    }
  } else if (autoScheduled) {
    rows.push({
      label: t("limit.reservation.resetTimeLabel"),
      value: resetsAt ? limitResetLabel(resetsAt, lang) : t("limit.reservation.resetUnknown"),
      testId: "usage-limit-reset-time",
    });
    rows.push({
      label: t("limit.reservation.execTimeLabel"),
      value: limitResetLabel(autoScheduled.resumeAt, lang),
      testId: "usage-limit-exec-time",
    });
    if (accountLabel) {
      rows.push({ label: t("limit.reservation.accountLabel"), value: accountLabel });
    }
    if (splitSupported) {
      rows.push({
        label: t("limit.reservation.scopeLabel"),
        value: t("limit.reservation.scopeOne"),
      });
    }
  } else if (notifyScheduled) {
    rows.push({
      label: t("limit.reservation.resetTimeLabel"),
      value: resetsAt ? limitResetLabel(resetsAt, lang) : t("limit.reservation.resetUnknown"),
      testId: "usage-limit-reset-time",
    });
    rows.push({
      label: t("limit.reservation.notifyTimeLabel"),
      value: limitResetLabel(notifyScheduled.notifyAt, lang),
      testId: "usage-limit-notify-time",
    });
    if (accountLabel) {
      rows.push({ label: t("limit.reservation.accountLabel"), value: accountLabel });
    }
    rows.push({
      label: t("limit.reservation.autoExecLabel"),
      value: t("limit.reservation.autoExecZero"),
    });
  } else if (notified) {
    if (resetsAt) {
      rows.push({
        label: t("limit.reservation.resetTimeLabel"),
        value: limitResetLabel(resetsAt, lang),
        testId: "usage-limit-reset-time",
      });
    }
    rows.push({
      label: t("limit.reservation.notifiedTimeLabel"),
      value: limitResetLabel(notified.notifiedAt, lang),
      testId: "usage-limit-notified-time",
    });
    if (accountLabel) {
      rows.push({ label: t("limit.reservation.accountLabel"), value: accountLabel });
    }
  } else if (cancelled && splitSupported) {
    if (resetsAt) {
      rows.push({
        label: t("limit.reservation.resetTimeLabel"),
        value: limitResetLabel(resetsAt, lang),
        testId: "usage-limit-reset-time",
      });
    }
    rows.push({
      label: t("limit.reservation.statusLabel"),
      value: t("limit.reservation.statusCancelled"),
      testId: "usage-limit-cancelled-status",
    });
    if (accountLabel) {
      rows.push({ label: t("limit.reservation.accountLabel"), value: accountLabel });
    }
    rows.push({
      label: t("limit.reservation.globalSettingLabel"),
      value: t("limit.reservation.globalSettingUnchanged"),
    });
  } else if (splitSupported && resetUnknown) {
    rows.push({
      label: t("limit.reservation.resetTimeLabel"),
      value: t("limit.reservation.resetUnknown"),
      testId: "usage-limit-reset-time",
    });
    rows.push({
      label: t("limit.reservation.statusLabel"),
      value: t("limit.reservation.statusNone"),
    });
    if (accountLabel) {
      rows.push({ label: t("limit.reservation.accountLabel"), value: accountLabel });
    }
    rows.push({
      label: t("limit.reservation.manualCheckLabel"),
      value: t("limit.reservation.manualCheckGuide"),
      testId: "usage-limit-unknown-guide",
    });
  }

  const actionBusy =
    offline || cancelMutation.isPending || changeMutation.isPending || stopMutation.isPending;

  return (
    <div
      ref={bindScope}
      data-testid="usage-limit-reservation"
      className="my-[var(--s2u)] space-y-[var(--s2u)]"
    >
      {notifDenied && (
        <div
          role="status"
          data-testid="usage-limit-notif-denied"
          className="flex flex-wrap items-center gap-[var(--s2u)] rounded-[var(--r-md)] bg-[var(--s2)] px-[var(--s2_5u)] py-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          <Bell aria-hidden="true" className="size-3.5 shrink-0" />
          <span className="min-w-0 flex-1">{t("limit.reservation.notifDeniedBanner")}</span>
          <Link
            to="/inbox"
            data-testid="usage-limit-open-inbox"
            className="font-medium text-[var(--fg)] underline underline-offset-2"
          >
            {t("limit.reservation.openInbox")}
          </Link>
        </div>
      )}

      {rows.length > 0 && (
        <dl
          data-testid="usage-limit-schedule"
          className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-[var(--s3u)] gap-y-1 rounded-[var(--r-md)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)]"
        >
          {rows.map((row) => (
            <div key={row.label} className="contents">
              <dt className="text-[var(--fg3)]">{row.label}</dt>
              <dd data-testid={row.testId} className="font-medium text-[var(--fg)]">
                {row.value}
              </dd>
            </div>
          ))}
        </dl>
      )}

      {autoScheduled && splitSupported && !showAlreadyStarted && (
        <p
          data-testid="usage-limit-cost-warning"
          className="flex items-start gap-[var(--s1_5u)] text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          <AlertTriangle aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
          <span>{t("limit.reservation.costWarning")}</span>
        </p>
      )}

      {autoScheduled && !splitSupported && (
        <p
          data-testid="usage-limit-legacy-note"
          className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          {t("limit.reservation.legacyNote")}
        </p>
      )}

      {showAlreadyStarted && splitSupported && (
        <div
          role="status"
          data-testid="usage-limit-already-started"
          className="space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          <p>{t("limit.reservation.alreadyStarted")}</p>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            data-testid="usage-limit-stop-turn"
            disabled={offline || stopMutation.isPending}
            onClick={() => stopMutation.mutate(captureScope(latestTurnId, false))}
          >
            <Square className="size-3.5" /> {t("limit.reservation.stopTurn")}
          </Button>
        </div>
      )}

      {activeFeedback?.kind === "already_notified" && (
        <p
          role="status"
          data-testid="usage-limit-already-notified"
          className="text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          {t("limit.reservation.alreadyNotified")}
        </p>
      )}

      {activeFeedback?.kind === "not_pending" && (
        <p
          role="status"
          data-testid="usage-limit-not-pending"
          className="text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          {t("limit.reservation.notPending")}
        </p>
      )}

      {activeFeedback?.kind === "owner_required" && (
        <p
          role="alert"
          data-testid="usage-limit-action-error"
          className="text-[length:var(--t-2xs)] text-failed"
        >
          {t("limit.reservation.ownerRequired")}
        </p>
      )}

      {activeFeedback?.kind === "action_failed" && (
        <div
          role="alert"
          data-testid="usage-limit-action-error"
          className="space-y-[var(--s2u)] rounded-[var(--r-md)] border border-status-failed/40 bg-status-failed/[0.08] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)]"
        >
          <p className="text-failed">{t("limit.reservation.actionFailed")}</p>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="usage-limit-recheck"
            disabled={offline}
            onClick={recheckStatus}
          >
            <RefreshCw className="size-3.5" /> {t("limit.reservation.recheck")}
          </Button>
        </div>
      )}

      {!showAlreadyStarted && autoScheduled && canCancelApi && (
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="pointer-coarse:min-h-11"
            data-testid="usage-limit-cancel-reservation"
            disabled={actionBusy}
            onClick={() =>
              cancelMutation.mutate({
                failedTurnId: autoScheduled.failedTurnId,
                captured: captureScope(autoScheduled.failedTurnId),
              })
            }
          >
            {t("limit.reservation.cancelAuto")}
          </Button>
          {canChangeApi && autoRevision && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="pointer-coarse:min-h-11"
              data-testid="usage-limit-change-reservation"
              disabled={actionBusy}
              onClick={() =>
                changeMutation.mutate({
                  failedTurnId: autoScheduled.failedTurnId,
                  mode: "notify",
                  expectedRevision: autoRevision,
                  captured: captureScope(autoScheduled.failedTurnId),
                })
              }
            >
              {t("limit.reservation.changeToNotify")}
            </Button>
          )}
        </div>
      )}

      {!showAlreadyStarted && notifyScheduled && canCancelApi && (
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="pointer-coarse:min-h-11"
            data-testid="usage-limit-cancel-reservation"
            disabled={actionBusy}
            onClick={() =>
              cancelMutation.mutate({
                failedTurnId: notifyScheduled.failedTurnId,
                captured: captureScope(notifyScheduled.failedTurnId),
              })
            }
          >
            {t("limit.reservation.cancelNotify")}
          </Button>
          {canChangeApi && notifyRevision && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="pointer-coarse:min-h-11"
              data-testid="usage-limit-change-reservation"
              disabled={actionBusy}
              onClick={() =>
                changeMutation.mutate({
                  failedTurnId: notifyScheduled.failedTurnId,
                  mode: "auto_resume",
                  expectedRevision: notifyRevision,
                  captured: captureScope(notifyScheduled.failedTurnId),
                })
              }
            >
              {t("limit.reservation.changeToAuto")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
