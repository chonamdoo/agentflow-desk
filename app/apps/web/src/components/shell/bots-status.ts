import { useQuery } from "@tanstack/react-query";
import type { BotsStatusPayload } from "@/components/bots/bots-api";
import { isMockMode, serverOrigin } from "@/lib/api";

export const BOTS_STATUS_KEY = ["shell", "bots-status"] as const;

async function fetchShellBotsStatus(): Promise<BotsStatusPayload | null> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/status`, { credentials: "include" });
    if (!res.ok) return null;
    return (await res.json()) as BotsStatusPayload;
  } catch {
    return null;
  }
}

export function useShellBotsStatus(enabled = !isMockMode && import.meta.env.MODE !== "test") {
  return useQuery({
    queryKey: BOTS_STATUS_KEY,
    queryFn: fetchShellBotsStatus,
    enabled,
    staleTime: 15_000,
    retry: false,
  });
}
