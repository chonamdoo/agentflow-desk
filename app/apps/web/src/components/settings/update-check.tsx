import { CODEDEN_VERSION } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { RefreshCw, RotateCcw } from "lucide-react";
import { useCallback, useRef } from "react";
import { canUpdate } from "@/components/shell/update-banner";
import { Button } from "@/components/ui/button";
import { serverOrigin, useClient } from "@/lib/api";
import { installSelfUpdate, rollbackSelfUpdate } from "@/lib/api/updates-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { updatesHostKey, updatesKey, useUpdates } from "@/lib/updates";
import {
  createUpdateCheckCoordinator,
  evaluateWebUpdate,
  isStrictSemver,
  useBrowserOnline,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";

function UpdateInstallButton({ busy }: { busy: boolean }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const install = useMutation({
    mutationFn: async () => {
      const guard = captureConnectionResponseGuard();
      const requestHostKey = guard.hostInstanceId ?? "local";
      const requestPeriod = useConnectionStore.getState().connectionPeriod;
      const status = await installSelfUpdate(client.updates);
      return { guard, requestHostKey, requestPeriod, status };
    },
    onSuccess: ({ guard, requestHostKey, requestPeriod, status }) => {
      const current = useConnectionStore.getState();
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        (current.hostInstanceId ?? "local") !== requestHostKey ||
        current.connectionPeriod !== requestPeriod
      ) {
        return;
      }
      queryClient.setQueryData(updatesHostKey(requestHostKey), status);
    },
  });
  return (
    <Button size="xs" onClick={() => install.mutate()} disabled={busy}>
      {t("settings.updateCheck.updateNow")}
    </Button>
  );
}

function UpdateRollbackAction({ busy, rollbackLabel }: { busy: boolean; rollbackLabel: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const rollback = useMutation({
    mutationFn: async () => {
      const guard = captureConnectionResponseGuard();
      const requestHostKey = guard.hostInstanceId ?? "local";
      const requestPeriod = useConnectionStore.getState().connectionPeriod;
      const status = await rollbackSelfUpdate(client.updates);
      return { guard, requestHostKey, requestPeriod, status };
    },
    onSuccess: ({ guard, requestHostKey, requestPeriod, status }) => {
      const current = useConnectionStore.getState();
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        (current.hostInstanceId ?? "local") !== requestHostKey ||
        current.connectionPeriod !== requestPeriod
      ) {
        return;
      }
      queryClient.setQueryData(updatesHostKey(requestHostKey), status);
    },
  });
  return (
    <>
      <Button
        size="xs"
        variant="outline"
        disabled={busy || rollback.isPending}
        onClick={() => rollback.mutate()}
      >
        <RotateCcw /> {rollbackLabel}
      </Button>
      {rollback.error && <p className="text-status-failed">{rollback.error.message}</p>}
    </>
  );
}

export function UpdateCheck({
  webBundleVersion = CODEDEN_VERSION,
}: {
  webBundleVersion?: string;
} = {}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const { data, fetchStatus, error: queryError } = useUpdates();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const snapshotServerVersion = useOptionalSnapshotData((s) => s.serverVersion, null);
  const settingsMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const browserOnline = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const online = browserOnline && !connectionLost;
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const lastSuccess = useUpdateNoticeStore((s) => s.lastSuccess);
  const checkFailure = useUpdateNoticeStore((s) => s.checkFailure);
  const recordSuccess = useUpdateNoticeStore((s) => s.recordSuccess);
  const recordFailure = useUpdateNoticeStore((s) => s.recordFailure);
  const clearFailure = useUpdateNoticeStore((s) => s.clearFailure);
  const selfUpdateAvailable = isCapabilityAvailable(capabilities, "app.self_update");
  const coordinatorRef = useRef(createUpdateCheckCoordinator());
  const rootRef = useCallback((_node: HTMLElement | null) => {
    const coordinator = coordinatorRef.current;
    return () => {
      coordinator.invalidate();
    };
  }, []);

  const refresh = useMutation({
    mutationFn: async (_vars: {
      token: number;
      guard: ReturnType<typeof captureConnectionResponseGuard>;
      requestHostKey: string;
      requestPeriod: number;
      requestOrigin: string;
      requestCheckedAt: string | null;
    }) => {
      clearFailure();
      await queryClient.cancelQueries({ queryKey: updatesKey });
      const status = await client.getUpdates({ refresh: true });
      return status;
    },
    onSuccess: (status, vars) => {
      if (!coordinatorRef.current.finish(vars.token)) return;
      const current = useConnectionStore.getState();
      if (
        !isConnectionResponseGuardCurrent(vars.guard) ||
        (current.hostInstanceId ?? "local") !== vars.requestHostKey ||
        current.connectionPeriod !== vars.requestPeriod ||
        serverOrigin !== vars.requestOrigin
      ) {
        return;
      }
      queryClient.setQueryData(updatesHostKey(vars.requestHostKey), status);
      if (!status.error && status.latest !== null && isStrictSemver(status.latest)) {
        recordSuccess(
          {
            latest: status.latest,
            checkedAt: status.checkedAt,
            serverVersion: status.current,
          },
          vars.requestHostKey,
        );
      }
    },
    onError: (err, vars) => {
      if (!coordinatorRef.current.finish(vars.token)) return;
      const current = useConnectionStore.getState();
      if (
        !isConnectionResponseGuardCurrent(vars.guard) ||
        (current.hostInstanceId ?? "local") !== vars.requestHostKey ||
        current.connectionPeriod !== vars.requestPeriod ||
        serverOrigin !== vars.requestOrigin
      ) {
        return;
      }
      recordFailure(
        err instanceof Error ? err.message : String(err),
        vars.requestCheckedAt,
        vars.requestHostKey,
      );
    },
  });

  const queryErrorMessage =
    queryError instanceof Error ? queryError.message : queryError ? String(queryError) : null;
  const evaluation = evaluateWebUpdate({
    webBundleVersion,
    snapshotServerVersion,
    status: data,
    lastSuccess,
    checkError: queryErrorMessage,
    checkFailure,
    isChecking: refresh.isPending || fetchStatus === "fetching",
    online,
    deferredVersion,
    noticesEnabled: settingsMode !== "off",
  });

  if (!data && online && !queryErrorMessage && !checkFailure) return null;

  const busy = data?.state === "installing" || data?.state === "restarting";
  const notConfigured =
    data?.checkConfigured === false &&
    !busy &&
    evaluation.phase !== "checking" &&
    evaluation.phase !== "offline" &&
    !queryErrorMessage &&
    !checkFailure;
  let text: string;
  if (notConfigured) {
    text = t("settings.updateCheck.notConfigured");
  } else if (evaluation.phase === "disabled") {
    text = t("settings.updateCheck.checksOff");
  } else if (data?.state === "installing") {
    text = t("settings.updateCheck.installing", { version: data.target ?? "" });
  } else if (data?.state === "restarting") {
    text = t("settings.updateCheck.restarting", { version: data.target ?? "" });
  } else if (data?.state === "installed") {
    text = t("settings.updateCheck.installedVersion", { version: data.target ?? "" });
  } else if (evaluation.phase === "checking") {
    text = t("settings.updates.titleChecking");
  } else if (evaluation.phase === "offline") {
    text = `${t("settings.updates.titleOffline")} · ${t("settings.updates.copyOffline")}`;
  } else if (evaluation.phase === "error") {
    text = evaluation.errorMessage
      ? t("settings.updateCheck.checkError", { error: evaluation.errorMessage })
      : t("settings.updates.titleError");
  } else if (evaluation.phase === "available" && evaluation.targetVersion) {
    text = t("settings.updateCheck.available", { version: evaluation.targetVersion });
  } else if (evaluation.phase === "current") {
    text = t("settings.updateCheck.latest");
  } else {
    text = t("settings.updateCheck.notChecked");
  }

  const rollbackLabel = data?.rollbackTo
    ? t("settings.updateCheck.rollbackTo", { version: data.rollbackTo })
    : t("settings.updateCheck.rollbackPrevious");
  const showInstall =
    evaluation.phase === "available" &&
    Boolean(data?.updateAvailable) &&
    Boolean(data && canUpdate(data)) &&
    data?.state === "idle";
  const showCheckButton =
    !notConfigured && evaluation.phase !== "disabled" && (data ? data.enabled : true);
  const triggerRefresh = () => {
    if (refresh.isPending || fetchStatus === "fetching") return;
    const token = coordinatorRef.current.start();
    if (token === null) return;
    const guard = captureConnectionResponseGuard();
    refresh.mutate({
      token,
      guard,
      requestHostKey: guard.hostInstanceId ?? "local",
      requestPeriod: useConnectionStore.getState().connectionPeriod,
      requestOrigin: serverOrigin,
      requestCheckedAt: data?.checkedAt ?? null,
    });
  };
  const sourceAfter = t("settings.updateCheck.sourceUpdateAfter");

  return (
    <div
      ref={rootRef}
      className="mt-[var(--s2u)] space-y-[var(--s1_5u)] text-[length:var(--t-2xs)]"
      data-testid="update-check"
      data-phase={notConfigured ? "not-configured" : evaluation.phase}
    >
      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
        <span
          data-testid="update-check-status-text"
          className={
            evaluation.phase === "available"
              ? "text-status-waiting"
              : "text-[var(--fg3,var(--muted-foreground))]"
          }
        >
          {text}
        </span>
        {((selfUpdateAvailable && showInstall) || showCheckButton) && (
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            {selfUpdateAvailable ? showInstall ? <UpdateInstallButton busy={busy} /> : null : null}
            {showCheckButton && (
              <Button
                size="xs"
                variant="ghost"
                onClick={triggerRefresh}
                disabled={refresh.isPending}
              >
                <RefreshCw className={refresh.isPending ? "animate-spin" : undefined} />{" "}
                {evaluation.phase === "error" || evaluation.phase === "offline"
                  ? t("settings.updates.retryBtn")
                  : t("settings.updateCheck.checkNow")}
              </Button>
            )}
          </div>
        )}
      </div>
      {!notConfigured &&
        (evaluation.phase === "error" ||
          evaluation.phase === "offline" ||
          evaluation.phase === "unverified") &&
        evaluation.lastKnownLatest && (
          <p
            className="text-[var(--fg3,var(--muted-foreground))] tabular-nums"
            data-testid="update-check-last-success"
          >
            {t("settings.updates.lastSuccessHint", { version: evaluation.lastKnownLatest })}
          </p>
        )}
      {evaluation.versionMismatch && evaluation.serverVersion && (
        <p
          className="text-[var(--fg3,var(--muted-foreground))] tabular-nums"
          data-testid="update-check-version-split"
        >
          {t("settings.updateCheck.versionSplit", {
            web: evaluation.webBundleVersion,
            server: evaluation.serverVersion,
          })}
        </p>
      )}
      {data?.source === "source" ? (
        <p className="text-[var(--fg3,var(--muted-foreground))]">
          {t("settings.updateCheck.sourceUpdateBefore")}{" "}
          <code className="font-mono">{data.command}</code>
          {sourceAfter === "." ? sourceAfter : ` ${sourceAfter}`}
        </p>
      ) : (
        data &&
        data.installed.length > 0 && (
          <p className="text-[var(--fg3,var(--muted-foreground))]" data-testid="installed-versions">
            {t("settings.updateCheck.installedPrefix")}{" "}
            {data.installed
              .map(
                (v) =>
                  `${v.version}${v.current ? t("settings.updateCheck.currentTag") : ""}${v.valid ? "" : t("settings.updateCheck.brokenTag")}`,
              )
              .join(", ")}
          </p>
        )
      )}
      {data?.state === "failed" && data.installError && (
        <p className="text-status-failed">
          {t("settings.updateCheck.lastUpdateFailed", { error: data.installError })}
        </p>
      )}
      {data?.warning && <p className="text-status-failed">{data.warning}</p>}
      {selfUpdateAvailable ? (
        data?.canRollback ? (
          <UpdateRollbackAction busy={busy} rollbackLabel={rollbackLabel} />
        ) : null
      ) : null}
    </div>
  );
}
