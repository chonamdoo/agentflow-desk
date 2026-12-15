import { CODEDEN_VERSION, type UpdateStatus } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { RefreshCw, RotateCcw } from "lucide-react";
import { canUpdate } from "@/components/shell/update-banner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { installSelfUpdate, rollbackSelfUpdate } from "@/lib/api/updates-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { updatesKey, useUpdates } from "@/lib/updates";

function UpdateInstallButton({ busy }: { busy: boolean }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const install = useMutation({
    mutationFn: () => installSelfUpdate(client.updates),
    onSuccess: (status: UpdateStatus) => queryClient.setQueryData(updatesKey, status),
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
    mutationFn: () => rollbackSelfUpdate(client.updates),
    onSuccess: (status: UpdateStatus) => queryClient.setQueryData(updatesKey, status),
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

export function UpdateCheck() {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const { data } = useUpdates();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const selfUpdateAvailable = isCapabilityAvailable(capabilities, "app.self_update");
  const refresh = useMutation({
    mutationFn: () => client.getUpdates({ refresh: true }),
    onSuccess: (status) => queryClient.setQueryData(updatesKey, status),
  });
  if (!data) return null;
  const busy = data.state === "installing" || data.state === "restarting";
  let text: string;
  if (!data.enabled) text = t("settings.updateCheck.checksOff");
  else if (data.state === "installing")
    text = t("settings.updateCheck.installing", { version: data.target ?? "" });
  else if (data.state === "restarting")
    text = t("settings.updateCheck.restarting", { version: data.target ?? "" });
  else if (data.state === "installed")
    text = t("settings.updateCheck.installedVersion", { version: data.target ?? "" });
  else if (data.updateAvailable)
    text = t("settings.updateCheck.available", { version: data.latest ?? "" });
  else if (data.error) text = t("settings.updateCheck.checkError", { error: data.error });
  else if (data.latest) text = t("settings.updateCheck.latest");
  else text = t("settings.updateCheck.notChecked");
  const rollbackLabel = data.rollbackTo
    ? t("settings.updateCheck.rollbackTo", { version: data.rollbackTo })
    : t("settings.updateCheck.rollbackPrevious");
  const showInstall = data.updateAvailable && canUpdate(data) && data.state === "idle";
  const bundleDiffersFromServer = data.current !== CODEDEN_VERSION;
  const triggerRefresh = () => {
    if (refresh.isPending) return;
    refresh.mutate();
  };
  const sourceAfter = t("settings.updateCheck.sourceUpdateAfter");

  return (
    <div className="mt-2 space-y-1.5 text-2xs" data-testid="update-check">
      <div className="flex flex-wrap items-center gap-2">
        <span className={data.updateAvailable ? "text-status-waiting" : "text-muted-foreground"}>
          {text}
        </span>
        {((selfUpdateAvailable && showInstall) || data.enabled) && (
          <div className="flex flex-wrap items-center gap-2">
            {selfUpdateAvailable ? showInstall ? <UpdateInstallButton busy={busy} /> : null : null}
            {data.enabled && (
              <Button
                size="xs"
                variant="ghost"
                onClick={triggerRefresh}
                disabled={refresh.isPending}
              >
                <RefreshCw className={refresh.isPending ? "animate-spin" : undefined} />{" "}
                {t("settings.updateCheck.checkNow")}
              </Button>
            )}
          </div>
        )}
      </div>
      {bundleDiffersFromServer && (
        <p className="text-muted-foreground tabular-nums" data-testid="update-check-version-split">
          {t("settings.updateCheck.versionSplit", {
            web: CODEDEN_VERSION,
            server: data.current,
          })}
        </p>
      )}
      {data.source === "source" ? (
        <p className="text-muted-foreground">
          {t("settings.updateCheck.sourceUpdateBefore")}{" "}
          <code className="font-mono">{data.command}</code>
          {sourceAfter === "." ? sourceAfter : ` ${sourceAfter}`}
        </p>
      ) : (
        data.installed.length > 0 && (
          <p className="text-muted-foreground" data-testid="installed-versions">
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
      {data.state === "failed" && data.installError && (
        <p className="text-status-failed">
          {t("settings.updateCheck.lastUpdateFailed", { error: data.installError })}
        </p>
      )}
      {data.warning && <p className="text-status-failed">{data.warning}</p>}
      {selfUpdateAvailable ? (
        data.canRollback ? (
          <UpdateRollbackAction busy={busy} rollbackLabel={rollbackLabel} />
        ) : null
      ) : null}
    </div>
  );
}
