import { QueryClient } from "@tanstack/react-query";
import { shouldRetryQuery } from "@/lib/query-retry";

export const APP_QUERY_STALE_TIME_MS = 10_000;

export function createAppQueryClient(): QueryClient {
  return new QueryClient({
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
}
