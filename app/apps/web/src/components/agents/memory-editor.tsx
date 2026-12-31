import { useQueryClient } from "@tanstack/react-query";
import { QueryErrorAlert } from "@/components/common/query-error-alert";
import { Chip } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { ConfigFilesView } from "./config-files-view";
import { useSkillSwitches } from "./skill-switches";
import { SkillSyncPanel } from "./skill-sync-panel";

export function MemoryEditor({ projectId }: { projectId: string | null }) {
  return (
    <ConfigFilesView
      projectId={projectId}
      kinds={["memory", "rule", "auto_memory"]}
      emptyText="No memory files found."
    />
  );
}

const SKILL_SWITCH_STAGES = [
  { label: "Off", desc: "Hidden from the agent and not offered in / commands" },
  { label: "Name only", desc: "Only the skill name is shown without its description" },
  { label: "You only", desc: "Hidden from the agent, but you can invoke it with /name" },
  { label: "On", desc: "Visible and available to the agent as written" },
] as const;

export function SkillsView({ projectId }: { projectId: string | null }) {
  const queryClient = useQueryClient();
  const switches = useSkillSwitches(projectId);
  const { t } = useI18n();
  const failed = switches.failed || switches.trustUnavailable;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-(--s3u)">
      <SkillSyncPanel
        onSynced={() => {
          void switches.refetch();
          void queryClient.invalidateQueries({ queryKey: ["agent-config-files"] });
          void queryClient.invalidateQueries({ queryKey: ["agent-config-file"] });
        }}
      />
      {failed && (
        <QueryErrorAlert
          testId="project-skills-query-error"
          title={t(switches.failed ? "skills.loadError" : "skills.trustError")}
          hint={t(switches.failed && switches.hasData ? "skills.lastKnown" : "skills.checkAgain")}
          retryLabel={t("skills.retry")}
          retrying={switches.isFetching}
          onRetry={() => void switches.refetch()}
        />
      )}
      <ConfigFilesView
        projectId={projectId}
        kinds={["skill"]}
        create="skill"
        placeholder="Describe when the skill applies and the steps to follow…"
        emptyText={failed ? "" : "No skills yet. Create one to teach agents a repeatable workflow."}
        selectOnClickOnly
        selectPrompt="목록에서 스킬을 선택하면 본문을 불러옵니다."
        addonsPending={switches.isPending}
        rowAddon={switches.addon}
        onFilesChanged={() => void switches.refetch()}
      />
      <div className="card hidden shrink-0 flex-wrap items-center gap-x-(--s4u) gap-y-(--s2u) px-(--s4u) py-(--s2u) text-2xs md:flex">
        <span className="font-semibold text-fg">Skill switch levels</span>
        {SKILL_SWITCH_STAGES.map((stage) => (
          <span key={stage.label} className="inline-flex items-center gap-(--s2u) text-fg3">
            <Chip className="px-(--s2u) py-(--s0_5u) text-3xs">{stage.label}</Chip>
            <span>{stage.desc}</span>
          </span>
        ))}
      </div>
      {switches.dialog}
    </div>
  );
}

/** Claude subagents (`.claude/agents`) and Codex agents (`.codex/agents`). */
export function SubagentsView({ projectId }: { projectId: string | null }) {
  return (
    <ConfigFilesView
      projectId={projectId}
      kinds={["subagent"]}
      create="subagent"
      placeholder="Describe the subagent's role, tools and what it returns…"
      emptyText="No subagents yet."
    />
  );
}
