import { useQuery } from "@tanstack/react-query";
import { useCallback, useState, useSyncExternalStore } from "react";
import { fetchBotPageBundle } from "../bots-api";
import { createExpiryMonitor } from "./expiry-monitor";
import { type ExpiryDeadline, remainingPreviewMs } from "./page-preview";

type Target = { readonly botId: string; readonly pageId: string };
type Selection = Target & { readonly scope: string };

function useExpired(deadline: ExpiryDeadline | null): boolean {
  const subscribe = useCallback(
    (notify: () => void) => {
      if (deadline === null) return () => {};
      const monitor = createExpiryMonitor(deadline, notify);
      return () => monitor.dispose();
    },
    [deadline],
  );
  return useSyncExternalStore(
    subscribe,
    () => deadline !== null && remainingPreviewMs(deadline) <= 0,
  );
}

export function usePagePreview(scope: string) {
  const [selection, select] = useState<Selection | null>(null);
  const close = useCallback(() => select(null), []);
  const active = selection?.scope === scope ? selection : null;
  if (selection && !active) select(null);

  const { data, error, isFetchedAfterMount, refetch } = useQuery({
    queryKey: ["bot-page-preview", active],
    enabled: active !== null,
    queryFn: async ({ signal }) => {
      if (!active) return null;
      const result = await fetchBotPageBundle(active.botId, active.pageId, signal);
      if (!result.ok) throw new Error(result.error);
      return result.bundle;
    },
    networkMode: "always",
    refetchInterval: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    retry: false,
    gcTime: 0,
  });

  const open = useCallback(
    (botId: string, pageId: string) => {
      if (active?.botId === botId && active.pageId === pageId) {
        void refetch();
      } else {
        select({ botId, pageId, scope });
      }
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

  const visibleBundle = active && !error && isFetchedAfterMount ? (data ?? null) : null;
  const expired = useExpired(visibleBundle?.displayDeadline ?? null);
  if (active && expired) select(null);

  return {
    bundle: expired ? null : visibleBundle,
    error: active ? error?.message : undefined,
    open,
    close,
    changed,
  };
}
