import type { ClaudeSdkStatus } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, Loader2, RotateCw, X } from "lucide-react";
import { useCallback } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const KEY = ["setup", "claude-sdk"] as const;

export function useClaudeSdkStatus(enabled: boolean) {
  const client = useClient();
  return useQuery({
    queryKey: KEY,
    queryFn: () => client.getClaudeSdkStatus(),
    enabled,
    refetchInterval: (query) => (query.state.data?.state === "installing" ? 700 : false),
  });
}

export function useInstallClaudeSdk() {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  return useCallback(async (): Promise<ClaudeSdkStatus | null> => {
    try {
      const status = await client.installClaudeSdk();
      queryClient.setQueryData<ClaudeSdkStatus>(KEY, status);
      return status;
    } catch (error) {
      toast.error(t("setup.claudeSupportStartError"), { description: (error as Error).message });
      return null;
    }
  }, [client, queryClient, t]);
}

function statusMessage(status: ClaudeSdkStatus, t: ReturnType<typeof useI18n>["t"]): string {
  switch (status.state) {
    case "installing":
      return status.progress ?? t("setup.claudeSupportInstalling");
    case "failed":
      return status.error ?? t("setup.claudeSupportFailed");
    default:
      return t("setup.claudeSupportMissing");
  }
}

export function ClaudeSupportRow() {
  const { t } = useI18n();
  const { data } = useClaudeSdkStatus(true);
  const install = useInstallClaudeSdk();
  if (!data || data.state === "ready") return null;
  const { state } = data;
  const markState = state === "failed" ? "no" : state === "installing" ? "idle" : "skip";
  const text = statusMessage(data, t);
  return (
    <div className="wrow sub" data-check="claude-sdk">
      <span className="mk shrink-0 transition-all duration-300" data-r={markState}>
        {state === "failed" ? (
          <X className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
        ) : state === "installing" ? (
          <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
        ) : (
          <Download className="size-3.5" aria-hidden="true" />
        )}
      </span>
      <div className="min-w-0 flex-1">
        <div className="t-ui font-medium text-foreground">{t("setup.claudeSupportTitle")}</div>
        <div
          className={cn(
            "t-2xs mt-0.5 break-words",
            state === "failed" ? "text-status-failed/90" : "ink3",
          )}
          title={text}
          data-testid="claude-sdk-message"
        >
          {text}
        </div>
      </div>
      {state === "failed" ? (
        <Button size="sm" variant="outline" onClick={() => void install()}>
          <RotateCw /> {t("setup.claudeSupportRetry")}
        </Button>
      ) : state === "missing" ? (
        <Button size="xs" variant="ghost" onClick={() => void install()}>
          <Download /> {t("setup.claudeSupportInstallNow")}
        </Button>
      ) : (
        <span />
      )}
    </div>
  );
}
