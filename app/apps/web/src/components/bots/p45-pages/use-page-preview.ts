import { useQuery } from "@tanstack/react-query";
import { useCallback, useState, useSyncExternalStore } from "react";
import { fetchBotPageBundle } from "../bots-api";
import type { PagePreview } from "./page-preview";

type Target = { botId: string; pageId: string };
type Selection = Target & { scope: string };

function remainingTime(deadline: NonNullable<PagePreview["displayDeadline"]>) {
  return (
    deadline.lifetime - Math.max(performance.now() - deadline.monotonic, Date.now() - deadline.wall)
  );
}

function useExpired(expiresAt: PagePreview["displayDeadline"]) {
  const subscribe = useCallback(
    (notify: () => void) => {
      if (expiresAt === null) return () => {};
      let timer: number;
      const check = () => {
        window.clearTimeout(timer);
        const remaining = remainingTime(expiresAt);
        if (remaining <= 0) notify();
        else timer = window.setTimeout(check, Math.min(remaining, 2147483647));
      };
      check();
      window.addEventListener("pageshow", check);
      window.addEventListener("focus", check);
      document.addEventListener("visibilitychange", check);
      document.addEventListener("resume", check);
      return () => {
        window.clearTimeout(timer);
        window.removeEventListener("pageshow", check);
        window.removeEventListener("focus", check);
        document.removeEventListener("visibilitychange", check);
        document.removeEventListener("resume", check);
      };
    },
    [expiresAt],
  );
  return useSyncExternalStore(subscribe, () => expiresAt !== null && remainingTime(expiresAt) <= 0);
}

export function usePagePreview(scope: string) {
  const [selection, select] = useState<Selection | null>(null);
  const close = useCallback(() => select(null), []);
  const active = selection?.scope === scope ? selection : null;
  if (selection && !active) select(null);
  const { data, error, isFetchedAfterMount, refetch } = useQuery({
    queryKey: ["bot-page-preview", active],
    enabled: !!active,
    queryFn: async ({ signal }) => {
      if (!active) return null;
      const result = await fetchBotPageBundle(active.botId, active.pageId, signal);
      if (!result.ok) throw new Error(result.error);
      return result.bundle;
    },
    networkMode: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (q) => (q.state.status === "error" ? false : 10000),
    retry: false,
    gcTime: 0,
  });
  const open = useCallback(
    (botId: string, pageId: string) => {
      if (active?.botId === botId && active.pageId === pageId) void refetch();
      else select({ botId, pageId, scope });
    },
    [active, refetch, scope],
  );
  const changed = useCallback(
    ({ botId, pageId }: Target, revoked: boolean) => {
      if (active?.botId !== botId || active.pageId !== pageId) return;
      if (revoked) close();
      else void refetch();
    },
    [active, close, refetch],
  );
  const expired = useExpired(data?.displayDeadline ?? null);
  if (active && expired) select(null);
  return {
    bundle: active && !expired && !error && isFetchedAfterMount ? data : null,
    error: error?.message,
    open,
    close,
    changed,
  };
}
