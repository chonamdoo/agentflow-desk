import { ConfigFilesView } from "./config-files-view";
import { useSkillSwitches } from "./skill-switches";

/** Memory files of every provider (CLAUDE.md, rules, auto memory, AGENTS.md), edited in place. */
export function MemoryEditor({ projectId }: { projectId: string | null }) {
  return (
    <ConfigFilesView
      projectId={projectId}
      kinds={["memory", "rule", "auto_memory"]}
      emptyText="No memory files found."
    />
  );
}

/**
 * Each provider's user and project skill folders (`<name>/SKILL.md`), each with a switch that
 * writes its provider's own setting.
 */
const SKILL_SWITCH_STAGES = [
  { label: "끔", desc: "에이전트에게 보이지도 않고 제안도 되지 않습니다" },
  { label: "이름만", desc: "설명 없이 이름만 보입니다" },
  { label: "나만", desc: "에이전트에게는 안 보이지만 내가 /이름으로 부를 수 있습니다" },
  { label: "켬", desc: "그대로 보입니다" },
] as const;

export function SkillsView({ projectId }: { projectId: string | null }) {
  const switches = useSkillSwitches(projectId);
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <ConfigFilesView
        projectId={projectId}
        kinds={["skill"]}
        create="skill"
        placeholder="Describe when the skill applies and the steps to follow…"
        emptyText="No skills yet. Create one to teach agents a repeatable workflow."
        rowAddon={switches.addon}
        onFilesChanged={() => void switches.refetch()}
      />
      <div className="hidden shrink-0 flex-wrap items-center gap-x-4 gap-y-1.5 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2 text-[11px] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))] md:flex">
        <span className="font-semibold text-foreground">스킬 스위치 네 단계</span>
        {SKILL_SWITCH_STAGES.map((stage) => (
          <span
            key={stage.label}
            className="inline-flex items-center gap-1.5 text-muted-foreground"
          >
            <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-px font-mono text-[10px] font-semibold text-foreground">
              {stage.label}
            </span>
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
