import { Chip } from "@/components/ui/design-system";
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
  const switches = useSkillSwitches(projectId);
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-(--s3u)">
      <ConfigFilesView
        key={projectId ?? "global"}
        projectId={projectId}
        kinds={["skill"]}
        create="skill"
        selectOnClickOnly
        addonsPending={switches.isPending}
        placeholder="Describe when the skill applies and the steps to follow…"
        emptyText="No skills yet. Create one to teach agents a repeatable workflow."
        unselectedText="Select a skill from the list to load its SKILL.md."
        rowAddon={switches.addon}
        onFilesChanged={() => void switches.refetch()}
      />
      <SkillSyncPanel onSynced={() => void switches.refetch()} />
      <div className="card hidden shrink-0 flex-wrap items-center gap-x-4 gap-y-1.5 px-4 py-2.5 text-2xs md:flex">
        <span className="font-semibold text-fg">Skill switch levels</span>
        {SKILL_SWITCH_STAGES.map((stage) => (
          <span key={stage.label} className="inline-flex items-center gap-1.5 text-fg3">
            <Chip className="px-2 py-px text-3xs">{stage.label}</Chip>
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
