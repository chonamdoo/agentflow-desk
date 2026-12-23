import { useQuery } from "@tanstack/react-query";
import type { BotsStatusPayload } from "@/components/bots/bots-api";
import { isMockMode, serverOrigin } from "@/lib/api";

export const BOTS_STATUS_KEY = ["shell", "bots-status"] as const;
export const LIVE_BOTS_STATUS = !isMockMode && import.meta.env.MODE !== "test";

async function fetchShellBotsStatus(): Promise<BotsStatusPayload> {
  const res = await fetch(`${serverOrigin}/api/bots/status`, { credentials: "include" });
  if (!res.ok) throw new Error(`bots status ${res.status}`);
  return (await res.json()) as BotsStatusPayload;
}

export function useBotsStatus(enabled = LIVE_BOTS_STATUS, staleTime = 0) {
  return useQuery({
    queryKey: BOTS_STATUS_KEY,
    queryFn: fetchShellBotsStatus,
    enabled,
    staleTime,
    retry: false,
  });
}
