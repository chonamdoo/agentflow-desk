import type { ServerDeployment } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { fetchServerDeployment } from "@/lib/api/updates-api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { formatAt } from "@/lib/cron";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { SettingRow, SettingsSection } from "./settings-ui";

const RESULT: Readonly<Record<ServerDeployment["state"], MessageKey>> = {
  confirmed: "settings.deployment.confirmed",
  rolled_back: "settings.deployment.rolledBackByPerson",
  cancelled: "settings.deployment.cancelled",
  needs_human: "settings.deployment.needsHuman",
  in_progress: "settings.deployment.inProgress",
  unknown: "settings.deployment.unknown",
};

const REASON: Readonly<Record<string, MessageKey>> = {
  active_runs: "settings.deployment.reason.activeRuns",
  stop_failed: "settings.deployment.reason.stopFailed",
  backup_failed: "settings.deployment.reason.backupFailed",
  interrupted: "settings.deployment.reason.interrupted",
  not_confirmed: "settings.deployment.reason.notConfirmed",
  return_failed: "settings.deployment.reason.returnFailed",
  migration_present: "settings.deployment.reason.migrationPresent",
  db_changed: "settings.deployment.reason.dbChanged",
  restore_failed: "settings.deployment.reason.restoreFailed",
  restore_mismatch: "settings.deployment.reason.restoreFailed",
  record_unreadable: "settings.deployment.reason.recordUnreadable",
  data_volume_changed: "settings.deployment.reason.dataVolumeChanged",
};

function resultKey(deployment: ServerDeployment): MessageKey {
  if (deployment.state === "rolled_back" && deployment.kind === "deploy") {
    return "settings.deployment.rolledBackAutomatically";
  }
  return RESULT[deployment.state];
}

export function ServerDeploymentSection() {
  const { t } = useI18n();
  if (!isCapabilityAvailable(useCapabilities(), "updates.server_deployment")) return null;
  return (
    <SettingsSection
      rows
      testId="server-deployment"
      title={t("settings.deployment.title")}
      description={t("settings.deployment.description")}
    >
      <DeploymentRows />
    </SettingsSection>
  );
}

function DeploymentRows() {
  const client = useClient();
  const { t, lang } = useI18n();
  const query = useQuery({
    queryKey: ["server-deployment"],
    queryFn: () => fetchServerDeployment(client.updates),
    refetchOnMount: "always",
    refetchInterval: (current) => (current.state.data?.state === "in_progress" ? 5000 : false),
    retry: false,
  });

  if (query.isPending) {
    return (
      <SettingRow label={t("settings.deployment.result")}>
        <span role="status" className="t-ui ink3">
          {t("settings.deployment.loading")}
        </span>
      </SettingRow>
    );
  }
  if (query.isError) {
    return (
      <SettingRow label={t("settings.deployment.result")}>
        <div role="alert" className="flex flex-wrap items-center gap-[var(--s2u)]">
          <span className="t-ui text-destructive">{t("settings.deployment.loadFailed")}</span>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={query.isFetching}
            onClick={() => void query.refetch()}
          >
            {t("inbox.tryAgain")}
          </Button>
        </div>
      </SettingRow>
    );
  }

  const deployment = query.data;
  const unverified =
    !deployment.verified &&
    (deployment.state === "rolled_back" || deployment.state === "cancelled");
  const reason = deployment.reason;
  const reasonKey = reason !== null && Object.hasOwn(REASON, reason) ? REASON[reason] : undefined;
  const releases: readonly (readonly [string, MessageKey, string | null])[] = [
    ["current", "settings.deployment.current", deployment.currentRelease],
    ["previous", "settings.deployment.previous", deployment.previousRelease],
    ["target", "settings.deployment.target", deployment.targetRelease],
  ];
  return (
    <>
      <SettingRow
        label={t("settings.deployment.result")}
        help={
          reason === null ? undefined : (
            <span data-testid="server-deployment-reason">
              {reasonKey ? t(reasonKey) : t("settings.deployment.reason.other", { code: reason })}
            </span>
          )
        }
      >
        <div
          role="status"
          data-testid="server-deployment-result"
          data-state={deployment.state}
          className="t-ui font-medium text-foreground"
        >
          {t(resultKey(deployment))}
          {unverified ? ` · ${t("settings.deployment.unverified")}` : null}
        </div>
      </SettingRow>
      {releases.map(([id, label, release]) => (
        <SettingRow key={id} label={t(label)}>
          <span
            data-testid={`server-deployment-${id}`}
            className="t-ui ink3 min-w-0 font-mono wrap-anywhere"
          >
            {release ?? t("settings.deployment.none")}
          </span>
        </SettingRow>
      ))}
      {deployment.finishedAt === null ? null : (
        <SettingRow label={t("settings.deployment.finishedAt")}>
          <time dateTime={deployment.finishedAt} className="t-ui ink3 tabular-nums">
            {formatAt(deployment.finishedAt, lang)}
          </time>
        </SettingRow>
      )}
    </>
  );
}
