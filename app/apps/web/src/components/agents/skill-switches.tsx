import { type AgentConfigFile, agentConfigFeatures } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { listQueryFailed } from "@/components/common/query-error-alert";
import { ApiRequestError, useClient } from "@/lib/api";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { fileKey, type RowAddon, useAgentConfigAuthScope } from "./config-files-view";
import { skillStateLabel, skillStateTitle } from "./skill-state";

export function isUnauthorizedError(error: unknown): boolean {
  return error instanceof ApiRequestError && error.status === 401;
}

export function isForbiddenError(error: unknown): boolean {
  return error instanceof ApiRequestError && (error.status === 403 || error.code === "forbidden");
}

export function useSkillSwitches(projectId: string | null) {
  const client = useClient();
  const providers = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const { unauthorized: authUnauthorized, authScope, checking } = useAgentConfigAuthScope();
  const queryKey = ["agent-config-skills", projectId, authScope];
  const list = useQuery({
    queryKey,
    queryFn: () => client.agentConfig.listSkills(projectId),
    enabled: !authUnauthorized && !checking,
  });

  const unauthorized =
    authUnauthorized || isUnauthorizedError(list.failureReason) || isUnauthorizedError(list.error);
  const forbidden =
    !unauthorized && (isForbiddenError(list.failureReason) || isForbiddenError(list.error));
  const blocked = unauthorized || forbidden;
  const byFile = new Map(
    (blocked ? [] : (list.data?.skills ?? [])).map((s) => [fileKey(s.file), s]),
  );
  const failed = !blocked && listQueryFailed(list);
  const hasData = !blocked && list.data !== undefined;
  const isFetching = !unauthorized && list.isFetching;
  const trustUnavailable =
    !blocked &&
    projectId !== null &&
    Boolean(list.data?.projectTrust?.issues?.some((issue) => issue.code === "unavailable"));

  const addon = (f: AgentConfigFile): RowAddon | undefined => {
    const skill = byFile.get(fileKey(f));
    if (!skill) return undefined;
    const descriptor = providers.find((p) => p.id === skill.provider);
    const descriptorFlag = descriptor?.capabilities?.skillSwitches;
    const supported =
      typeof descriptorFlag === "boolean"
        ? descriptorFlag
        : agentConfigFeatures[skill.provider]?.skillSwitches;
    if (!supported) return undefined;
    const label = skillStateLabel(skill);
    const title = skillStateTitle(skill);
    return {
      muted: !skill.enabled,
      chip: label ? (
        <span className="text-fg3" title={title}>
          {label}
        </span>
      ) : undefined,
    };
  };

  return {
    addon,
    dialog: null,
    failed,
    forbidden,
    hasData,
    isFetching,
    isPending: list.isPending,
    trustUnavailable,
    unauthorized,
    refetch: async () => {
      if (useConnectionStore.getState().auth === "unauthorized") return undefined;
      return list.refetch();
    },
  };
}
