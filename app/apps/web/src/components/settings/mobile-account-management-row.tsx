import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Switch } from "@/components/ui/switch";
import { ApiRequestError, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { SettingRow } from "./settings-ui";

const queryKey = ["mobile-access", "account-management"] as const;

export function MobileAccountManagementRow() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const setting = useQuery({
    queryKey,
    queryFn: () => client.mobileAccess.getAccountManagement(),
  });
  const save = useMutation({
    mutationFn: (enabled: boolean) => client.mobileAccess.setAccountManagement(enabled),
    onSuccess: (enabled) => queryClient.setQueryData(queryKey, enabled),
    onError: (error) =>
      toast.error(t("settings.mobileAccounts.saveFailed"), { description: error.message }),
  });
  const ownerOnly = save.error instanceof ApiRequestError && save.error.code === "owner_required";
  const label = t("settings.mobileAccounts.label");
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
              : t("settings.mobileAccounts.help")
      }
    >
      <Switch
        checked={setting.data === true}
        aria-label={label}
        data-testid="mobile-account-management-toggle"
        disabled={
          viewOnly || disconnected || ownerOnly || setting.data === undefined || save.isPending
        }
        onCheckedChange={(checked) => save.mutate(checked)}
      />
    </SettingRow>
  );
}
