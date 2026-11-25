import { Bot, CircleDot, GitPullRequest, ListTodo, Workflow } from "lucide-react";
import { RoleChat } from "@/components/orchestration/role-chat";
import { useProject } from "@/lib/queries";
import { SuggestionGrid } from "./home";

const suggestions = [
  { icon: ListTodo, text: "What's running in this project right now?" },
  { icon: CircleDot, text: "Triage the open issues and tell me which are ready" },
  { icon: GitPullRequest, text: "Which pull requests need attention?" },
  { icon: Workflow, text: "Plan the next piece of work and start an agent on it" },
];

/** A project's PM chat (§8.1): triages, plans, starts and steers agent sessions. */
export function PmPage({ projectId }: { projectId: string }) {
  const project = useProject(projectId);
  if (!project) return null;
  return (
    <RoleChat
      kind="pm"
      projectId={projectId}
      empty={(draftKey) => (
        <div className="relative flex flex-1 flex-col items-center justify-center px-6 py-10">
          <div className="mb-5 flex size-[72px] items-center justify-center rounded-2xl border border-[var(--line,var(--border))] bg-[var(--s2,var(--card))] shadow-[var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))]">
            <Bot className="size-8 text-[var(--sealed,oklch(0.720_0.170_278))]" />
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
