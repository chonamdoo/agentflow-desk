import type { ClaudeSdkStatus } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { toast } from "sonner";
import { NaraItem, NaraMark } from "@/components/nara";
import { Button } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

export const CLAUDE_SDK_KEY = ["setup", "claude-sdk"] as const;
const KEY = CLAUDE_SDK_KEY;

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
  const text = statusMessage(data, t);
  return (
    <NaraItem
      data-check="claude-sdk"
      lead={
        <NaraMark
          state={state === "failed" ? "failed" : state === "installing" ? "busy" : "empty"}
        />
      }
      title={t("setup.claudeSupportTitle")}
      sub={text}
      subTestId="claude-sdk-message"
      tone={state === "failed" ? "failed" : undefined}
      action={
        state === "installing" ? null : (
          <Button size="line" variant="tonal" onClick={() => void install()}>
            {t(state === "failed" ? "setup.claudeSupportRetry" : "setup.claudeSupportInstallNow")}
          </Button>
        )
      }
    />
  );
}
