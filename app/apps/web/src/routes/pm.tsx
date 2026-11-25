import { CircleDot, GitPullRequest, ListTodo, Workflow } from "lucide-react";
import { ReadOnlyBadge } from "@/components/orchestration/role-badge";
import { RoleChat } from "@/components/orchestration/role-chat";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { BotCharacter } from "@/components/ui/design-system";
import { useProject } from "@/lib/queries";
import { SuggestionGrid } from "./home";

const suggestions = [
  { icon: ListTodo, text: "What's running in this project right now?" },
  { icon: CircleDot, text: "Triage the open issues and tell me which are ready" },
  { icon: GitPullRequest, text: "Which pull requests need attention?" },
  { icon: Workflow, text: "Plan the next piece of work and start an agent on it" },
];

export function PmPage({ projectId }: { projectId: string }) {
  const project = useProject(projectId);
  if (!project) return null;
  return (
    <RoleChat
      kind="pm"
      projectId={projectId}
      empty={(draftKey) => (
        <div className="relative flex flex-1 flex-col items-center justify-center px-6 py-10">
          <div className="mb-5 flex size-[72px] items-center justify-center rounded-[var(--r-xl,16px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--card))] shadow-[var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))]">
            <BotCharacter
              silhouette="shield"
              state="IDLE"
              hueIndex={6}
              ground="s2"
              size={40}
              showPip={false}
            />
          </div>
          <div className="mb-3 flex flex-wrap items-center justify-center gap-2">
            <span
              className="inline-flex h-6 items-center gap-1.5 rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 text-2xs font-medium text-[var(--fg2,var(--foreground))]"
              data-testid="pm-project-context-pill"
            >
              <ProjectTile project={project} />
              <span>{project.name}</span>
            </span>
            <ReadOnlyBadge />
          </div>
          <h2 className="text-[28px] font-semibold leading-tight tracking-[-0.03em] text-[var(--fg,var(--foreground))]">
            {project.name} PM
          </h2>
          <p className="mt-2.5 max-w-md text-center text-sm leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            The project manager sees everything running in {project.name}, triages issues and starts
            agent sessions. It works read-only; agents make the changes.
          </p>
          <SuggestionGrid draftKey={draftKey} items={suggestions} />
        </div>
      )}
    />
  );
}
