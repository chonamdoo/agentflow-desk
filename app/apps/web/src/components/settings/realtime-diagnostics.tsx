import { useMutation, useQuery } from "@tanstack/react-query";
import { Radio } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { resolveRealtimeAuthentication } from "@/lib/api/ws-ticket";
import { useI18n } from "@/lib/i18n";
import { SettingRow, SettingsSection } from "./settings-ui";

export function RealtimeDiagnosticsSection() {
  const client = useClient();
  const { t } = useI18n();

  const authStatusQuery = useQuery({
    queryKey: ["diagnostics", "realtime-auth-context"] as const,
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    staleTime: 15_000,
    retry: false,
  });

  const authDecision = authStatusQuery.data
    ? resolveRealtimeAuthentication(authStatusQuery.data)
    : null;
  const isSshAttach = authDecision?.reason === "ssh_attach_cookie";

  const probeMutation = useMutation({
    mutationFn: () => client.diagnostics.probeTicketedWs(),
  });

  return (
    <SettingsSection
      rows
      testId="settings-diagnostics-ws"
      title={t("settings.diagnostics.wsCheck")}
      description={t("settings.diagnostics.wsCheckDesc")}
    >
      <SettingRow
        label={t("settings.diagnostics.wsCheck")}
        help={
          authDecision
            ? authDecision.strategy === "ticket"
              ? t("settings.diagnostics.wsAuthTicket")
              : t("settings.diagnostics.wsAuthCookie")
            : undefined
        }
      >
        <Button
          type="button"
          size="sm"
          variant="outline"
          data-testid="diagnostics-ws-probe-btn"
          disabled={probeMutation.isPending || isSshAttach}
          onClick={() => probeMutation.mutate()}
        >
          <Radio className="mr-1.5 size-3.5" />
          {probeMutation.isPending
            ? t("settings.diagnostics.wsRunning")
            : t("settings.diagnostics.wsRun")}
        </Button>
      </SettingRow>

      {(probeMutation.isSuccess || probeMutation.isError) && (
        <div className="px-[var(--s4u)] py-[var(--s2_5u)] text-xs">
          {probeMutation.isSuccess && (
            <p className="text-[var(--done)]" data-testid="diagnostics-ws-probe-result">
              {t("settings.diagnostics.wsPass", {
                latencyMs: probeMutation.data.latencyMs,
                ttl: probeMutation.data.expiresInSec,
              })}
            </p>
          )}
          {probeMutation.isError && (
            <p className="text-[var(--needs)]" data-testid="diagnostics-ws-probe-error">
              {probeMutation.error instanceof Error
                ? probeMutation.error.message
                : String(probeMutation.error)}
            </p>
          )}
        </div>
      )}
    </SettingsSection>
  );
}
