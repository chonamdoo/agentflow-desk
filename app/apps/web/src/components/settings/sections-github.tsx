import { useQuery } from "@tanstack/react-query";
import { CheckCircle2, CircleAlert, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { SettingRow, SettingsSection } from "./settings-ui";

/** GitHub connection (§9): the `gh` login CodeDen reads at runtime, and which projects use it. */
export function GithubSettings() {
  const client = useClient();
  const { t } = useI18n();
  const projects = useSnapshotData((s) => s.projects, []);
  const { data, isFetching, refetch, error } = useQuery({
    queryKey: ["github", "connection"],
    queryFn: () => client.github.connection(),
  });
  const connected = data?.connected ?? false;
  const sourceLabel =
    data?.source === "keychain"
      ? t("settings.github.sourceKeychain")
      : t("settings.github.sourceCli");
  return (
    <SettingsSection title={t("settings.github.title")} description={t("settings.github.desc")}>
      <SettingRow
        label={t("settings.github.connection")}
        help={
          error
            ? error.message
            : connected
              ? data?.login
                ? t("settings.github.signedInAs", { login: data.login, source: sourceLabel })
                : t("settings.github.signedIn", { source: sourceLabel })
              : (data?.message ?? t("settings.github.checking"))
        }
      >
        <div className="flex items-center gap-2" data-testid="github-connection">
          <span
            className={cn(
              "inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-2xs font-medium",
              connected
                ? "bg-status-done/12 text-status-done shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-done)_28%,transparent)]"
                : "bg-status-waiting/12 text-status-waiting shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-waiting)_28%,transparent)]",
            )}
          >
            {connected ? (
              <CheckCircle2 className="size-3.5" />
            ) : (
              <CircleAlert className="size-3.5" />
            )}
            {data
              ? connected
                ? t("settings.github.connected")
                : t("settings.github.notConnected")
              : "…"}
          </span>
          <Button size="sm" variant="outline" onClick={() => void refetch()} disabled={isFetching}>
            <RefreshCw className={cn(isFetching && "animate-spin")} />{" "}
            {t("settings.github.recheck")}
          </Button>
        </div>
      </SettingRow>
      {projects.map((p) => (
        <SettingRow
          key={p.id}
          label={p.name}
          help={
            p.kind === "github"
              ? `${p.github.owner}/${p.github.repo}`
              : t("settings.github.noRemote")
          }
        >
          <span className="text-2xs text-muted-foreground">
            {p.kind === "github"
              ? t("settings.github.issuePrFlow")
              : t("settings.github.localOnly")}
          </span>
        </SettingRow>
      ))}
    </SettingsSection>
  );
}
