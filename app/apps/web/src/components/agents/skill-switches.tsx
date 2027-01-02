import { type AgentConfigFile, agentConfigFeatures } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { listQueryFailed } from "@/components/common/query-error-alert";
import { UnsupportedCapabilityReason } from "@/components/common/unsupported-capability";
import { ApiRequestError, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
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
  const { lang } = useI18n();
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
    const providerId = skill?.provider ?? f.provider;
    if (providerId === "all") return undefined;
    const descriptor = providers.find((p) => p.id === providerId);
    const descriptorFlag = descriptor?.capabilities?.skillSwitches;
    const supported =
      typeof descriptorFlag === "boolean"
        ? descriptorFlag
        : agentConfigFeatures[providerId]?.skillSwitches;
    if (!supported) {
      if (f.kind !== "skill" && !skill) return undefined;
      const reason =
        lang === "ko"
          ? "이 제공자는 스킬 켜기·끄기 상태를 지원하지 않아요"
          : "This provider doesn't support toggling skills";
      const chipText = lang === "ko" ? "상태 제어 미지원" : "Toggle unsupported";
      return {
        muted: false,
        chip: (
          <UnsupportedCapabilityReason
            variant="chip"
            testId={`skill-switch-unsupported-${providerId}`}
            reason={chipText}
            title={reason}
          />
        ),
      };
    }
    if (!skill) return undefined;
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
