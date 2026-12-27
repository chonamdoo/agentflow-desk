import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Switch } from "@/components/ui/switch";
import { ApiRequestError } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { SettingRow } from "./settings-ui";

export function MobileAccessRow({
  queryKey,
  read,
  write,
  labelKey,
  helpKey,
  testId,
  ownerDevice = true,
}: {
  readonly queryKey: readonly string[];
  readonly read: (signal?: AbortSignal) => Promise<boolean>;
  readonly write: (enabled: boolean) => Promise<boolean>;
  readonly labelKey: MessageKey;
  readonly helpKey: MessageKey;
  readonly testId: string;
  readonly ownerDevice?: boolean;
}) {
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const setting = useQuery({ queryKey, queryFn: ({ signal }) => read(signal) });
  const save = useMutation({
    mutationFn: write,
    onMutate: () => queryClient.cancelQueries({ queryKey }),
    onSuccess: async (enabled) => {
      await queryClient.cancelQueries({ queryKey });
      queryClient.setQueryData(queryKey, enabled);
      void queryClient.invalidateQueries({ queryKey });
    },
    onError: (error) => {
      toast.error(t("settings.mobileAccounts.saveFailed"), { description: error.message });
      void queryClient.invalidateQueries({ queryKey });
    },
  });
  const ownerOnly =
    !ownerDevice || (save.error instanceof ApiRequestError && save.error.code === "owner_required");
  const label = t(labelKey);
  return (
    <SettingRow
      label={label}
      help={
        viewOnly
          ? VIEW_ONLY_CHANGE_REASON
          : ownerOnly
            ? t("settings.mobileAccounts.ownerOnly")
            : setting.isError
              ? t("settings.mobileAccounts.loadFailed")
              : t(helpKey)
      }
    >
      <Switch
        checked={setting.data === true}
        aria-label={label}
        data-testid={testId}
        disabled={
          viewOnly || disconnected || ownerOnly || setting.data === undefined || save.isPending
        }
        onCheckedChange={(checked) => save.mutate(checked)}
      />
    </SettingRow>
  );
}
