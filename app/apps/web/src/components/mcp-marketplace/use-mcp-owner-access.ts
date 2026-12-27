import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";

export function useMcpOwnerAccess() {
  const client = useClient();
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const session = useQuery({
    queryKey: ["auth", "status", "mcp-owner"],
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    staleTime: 30_000,
    retry: false,
  });
  const reason = viewOnly
    ? t("mcp.owner.viewOnly")
    : session.data && session.data.mode !== "loopback"
      ? t("mcp.owner.remote")
      : session.isError
        ? t("mcp.owner.unknown")
        : null;
  return { blocked: viewOnly || session.data?.mode !== "loopback", viewOnly, reason };
}
