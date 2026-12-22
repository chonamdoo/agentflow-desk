import { MutationCache, QueryClient } from "@tanstack/react-query";
import { snapshotKey } from "@/lib/queries";
import { shouldRetryQuery } from "@/lib/query-retry";
import { isArchivedRefusal } from "@/lib/send-to-session";

export const APP_QUERY_STALE_TIME_MS = 10_000;

export function createAppQueryClient(): QueryClient {
  const client: QueryClient = new QueryClient({
    mutationCache: new MutationCache({
      onError: (error) => {
        if (isArchivedRefusal(error)) void client.invalidateQueries({ queryKey: snapshotKey });
      },
    }),
    defaultOptions: {
      queries: {
        staleTime: APP_QUERY_STALE_TIME_MS,
        refetchOnWindowFocus: false,
        retry: shouldRetryQuery,
      },
      mutations: {
        networkMode: "always",
        retry: false,
      },
    },
  });
  return client;
}
