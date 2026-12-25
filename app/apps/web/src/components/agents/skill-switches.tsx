import { type AgentConfigFile, agentConfigFeatures } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import { fileKey, type RowAddon } from "./config-files-view";
import { skillStateLabel, skillStateTitle } from "./skill-state";

export function useSkillSwitches(projectId: string | null) {
  const client = useClient();
  const queryKey = ["agent-config-skills", projectId];
  const list = useQuery({ queryKey, queryFn: () => client.agentConfig.listSkills(projectId) });

  const byFile = new Map((list.data?.skills ?? []).map((s) => [fileKey(s.file), s]));

  const addon = (f: AgentConfigFile): RowAddon | undefined => {
    const skill = byFile.get(fileKey(f));
    if (!skill || !agentConfigFeatures[skill.provider]?.skillSwitches) return undefined;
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

  return { addon, dialog: null, isPending: list.isPending, refetch: () => list.refetch() };
}
