import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import type { CSSProperties } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { runnerStatusText } from "@/lib/runner-status";
import { useConnectionStore } from "@/stores/connection";
import { SettingsSection } from "./settings-ui";

export function RunnerDiagnosticsSection() {
  const client = useClient();
  const { t } = useI18n();
  const socketState = useConnectionStore((s) => s.socket);
  const liveRunner = useOptionalSnapshotData((s) => s.runner, null);
  const liveStatus = runnerStatusText(socketState, liveRunner);

  const runnersQuery = useQuery({
    queryKey: ["diagnostics", "runner-status"] as const,
    queryFn: ({ signal }) => client.diagnostics.getRunnerStatus({ signal }),
    staleTime: 10_000,
    retry: false,
  });

  return (
    <SettingsSection
      testId="settings-diagnostics-runners"
      title={t("settings.diagnostics.runners")}
      description={t("settings.diagnostics.runnersDesc")}
    >
      <div className="space-y-[var(--s3u)] p-[var(--s4u)]">
        <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
          <div className="flex items-center gap-[var(--s2u)] text-xs">
            <span className="text-[var(--fg3)]">{t("settings.diagnostics.liveConnection")}:</span>
            <span
              className="badge"
              data-testid="runner-live-status"
              style={
                {
                  "--tone":
                    liveStatus.tone === "done"
                      ? "var(--done)"
                      : liveStatus.tone === "failed"
                        ? "var(--needs)"
                        : "var(--fg3)",
                } as CSSProperties
              }
            >
              {liveStatus.label}
            </span>
          </div>
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="diagnostics-runners-refresh"
            disabled={runnersQuery.isFetching}
            onClick={() => void runnersQuery.refetch()}
          >
            <RefreshCw className="mr-1.5 size-3.5" />
            {t("settings.diagnostics.refresh")}
          </Button>
        </div>

        {runnersQuery.isPending ? (
          <p className="text-xs text-[var(--fg3)]">{t("settings.diagnostics.loading")}</p>
        ) : runnersQuery.isError ? (
          <p className="text-xs text-[var(--needs)]" data-testid="diagnostics-runners-error">
            {t("settings.diagnostics.error")}:{" "}
            {runnersQuery.error instanceof Error
              ? runnersQuery.error.message
              : String(runnersQuery.error)}
          </p>
        ) : runnersQuery.data.runners.length === 0 ? (
          <p className="text-xs text-[var(--fg3)]" data-testid="diagnostics-runners-empty">
            {t("settings.diagnostics.emptyRunners")}
          </p>
        ) : (
          <ul className="space-y-[var(--s2u)]" data-testid="diagnostics-runners-list">
            {runnersQuery.data.runners.map((runner) => (
              <li
                key={runner.id}
                data-testid={`diagnostics-runner-row-${runner.id}`}
                className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/60 p-[var(--s3u)] text-xs"
              >
                <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                  <div className="flex items-center gap-[var(--s1_5u)]">
                    <span className="font-mono font-medium text-[var(--fg)]">{runner.id}</span>
                    <span className="chip t-3xs">{runner.backend}</span>
                    {runner.home && <span className="chip t-3xs">home</span>}
                  </div>
                  <span
                    className="badge"
                    style={
                      {
                        "--tone":
                          runner.state === "connected" || runner.state === "ready"
                            ? "var(--done)"
                            : runner.state === "failed" || runner.state === "disconnected"
                              ? "var(--needs)"
                              : "var(--fg3)",
                      } as CSSProperties
                    }
                  >
                    {runner.state}
                  </span>
                </div>
                <dl className="mt-[var(--s2u)] grid grid-cols-2 gap-[var(--s1_5u)] text-[var(--fg3)] sm:grid-cols-3">
                  <div>
                    <dt>runnerId</dt>
                    <dd className="font-mono text-[var(--fg)]">{runner.runnerId ?? "—"}</dd>
                  </div>
                  <div>
                    <dt>version</dt>
                    <dd className="font-mono text-[var(--fg)]">{runner.version ?? "—"}</dd>
                  </div>
                  <div>
                    <dt>lastSeenAt</dt>
                    <dd className="font-mono text-[var(--fg)]">{runner.lastSeenAt ?? "—"}</dd>
                  </div>
                </dl>
                {runner.lastError && (
                  <p className="mt-[var(--s1_5u)] font-mono text-[var(--needs)]">
                    {runner.lastError}
                  </p>
                )}
              </li>
            ))}
          </ul>
        )}
      </div>
    </SettingsSection>
  );
}
