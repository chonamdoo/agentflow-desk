import {
  CAPABILITIES_SCHEMA,
  COMPLETION_CHECKS_CAPABILITY,
  CompletionChecksSettings,
  type CompletionChecksUpdate,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { serverOrigin } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { useCapabilities } from "@/lib/capabilities";

const http = createFetcher(serverOrigin);

const path = (projectId: string) => `/projects/${encodeURIComponent(projectId)}/completion-checks`;
const parse = (value: unknown) => CompletionChecksSettings.parse(value);
const key = (projectId: string) => ["completion-checks", projectId] as const;

export function useCompletionChecksAvailable(): boolean {
  const capabilities = useCapabilities();
  return (
    capabilities?.schema === CAPABILITIES_SCHEMA &&
    capabilities.items[COMPLETION_CHECKS_CAPABILITY]?.state === "available"
  );
}

export function useCompletionChecksSettings(projectId: string, enabled: boolean) {
  return useQuery({
    queryKey: key(projectId),
    queryFn: () => http.get(path(projectId), parse),
    enabled,
    staleTime: 0,
    retry: false,
  });
}

export function useSaveCompletionChecks(projectId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (update: CompletionChecksUpdate) =>
      http.call("PUT", path(projectId), update, parse),
    onSuccess: (settings) => queryClient.setQueryData(key(projectId), settings),
    onError: () => queryClient.invalidateQueries({ queryKey: key(projectId) }),
  });
}
