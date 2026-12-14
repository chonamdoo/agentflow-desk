import { QueryClient, QueryClientContext, useQuery } from "@tanstack/react-query";
import { useCallback, useContext, useMemo, useState, useSyncExternalStore } from "react";
import { fetchBotPageBundle } from "../bots-api";
import { createExpiryStore } from "./expiry-monitor";
import type { ExpiryDeadline } from "./page-preview";

type Target = { readonly botId: string; readonly pageId: string };
type Selection = Target & { readonly scope: string };

function useExpired(deadline: ExpiryDeadline | null): boolean {
  const store = useMemo(() => createExpiryStore(deadline), [deadline]);
  return useSyncExternalStore(store.subscribe, store.getSnapshot);
}

export function usePagePreview(scope: string) {
  const contextClient = useContext(QueryClientContext);
  const [fallbackClient] = useState(
    () => new QueryClient({ defaultOptions: { queries: { retry: false } } }),
  );
  const activeClient = contextClient ?? fallbackClient;

  const [selection, select] = useState<Selection | null>(null);
  const close = useCallback(() => select(null), []);
  const active = selection?.scope === scope ? selection : null;
  if (selection && !active) select(null);

  const { data, error, isPending, isFetching, isFetchedAfterMount, refetch } = useQuery(
    {
      queryKey: ["bot-page-preview", active],
      enabled: active !== null,
      queryFn: async ({ signal }) => {
        if (!active) return null;
        const result = await fetchBotPageBundle(active.botId, active.pageId, signal);
        if (!result.ok) throw new Error(result.error);
        return result.bundle;
      },
      networkMode: "always",
      staleTime: 0,
      refetchOnMount: "always",
      refetchInterval: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      retry: false,
      gcTime: 0,
    },
    activeClient,
  );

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
  const loading = active !== null && (isPending || (isFetching && !isFetchedAfterMount));
  const expired = useExpired(visibleBundle?.displayDeadline ?? null);
  if (active && expired) select(null);

  return {
    bundle: expired ? null : visibleBundle,
    loading: expired ? false : loading,
    error: active ? error?.message : undefined,
    open,
    close,
    changed,
  };
}
