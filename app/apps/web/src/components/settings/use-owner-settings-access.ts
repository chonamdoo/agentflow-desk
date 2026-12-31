import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import { useConnectionStore } from "@/stores/connection";

export type OwnerSettingsAccess = "owner" | "device" | "checking" | "unknown";

export function useOwnerSettingsAccess(): OwnerSettingsAccess {
  const client = useClient();
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const draftScope = useConnectionStore((s) => s.draftScope);
  const checkingIdentity = useConnectionStore((s) => s.checkingDrafts);
  const session = useQuery({
    queryKey: ["auth", "status", "owner-settings", hostKey],
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    staleTime: 30_000,
    retry: false,
  });
  if (viewOnly) return "device";
  if (session.isError) return "unknown";
  if (!session.data) return "checking";
  if (session.data.mode === "ssh-attach") return "owner";
  if (session.data.mode !== "loopback") return "device";
  if (!client.draftIdentity) return "owner";
  if (draftScope) return draftScope.deviceId === null ? "owner" : "device";
  return checkingIdentity ? "checking" : "device";
}
