import { CircleDot, GitPullRequest, ListTodo, Workflow } from "lucide-react";
import { ReadOnlyBadge } from "@/components/orchestration/role-badge";
import { RoleChat } from "@/components/orchestration/role-chat";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { BotCharacter } from "@/components/ui/design-system";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useProject } from "@/lib/queries";
import { SuggestionGrid } from "./home";

const suggestionKeys: { icon: typeof ListTodo; key: MessageKey }[] = [
  { icon: ListTodo, key: "pm.suggestion1" },
  { icon: CircleDot, key: "pm.suggestion2" },
  { icon: GitPullRequest, key: "pm.suggestion3" },
  { icon: Workflow, key: "pm.suggestion4" },
];

export function PmPage({ projectId, embedded = false }: { projectId: string; embedded?: boolean }) {
  const project = useProject(projectId);
  const { t } = useI18n();
  if (!project) return null;
  const suggestions = suggestionKeys.map((s) => ({ icon: s.icon, text: t(s.key) }));
  return (
    <RoleChat
      kind="pm"
      projectId={projectId}
      hideHeader={embedded}
      empty={(draftKey) => (
        <div className="relative flex min-h-full min-w-0 flex-1 flex-col items-center justify-center px-4 pt-6 pb-10 [overflow-wrap:anywhere] sm:px-6">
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
              className="inline-flex min-h-6 min-w-0 max-w-full items-center gap-1.5 rounded-full border border-border bg-secondary px-2.5 text-2xs font-medium"
              data-testid="pm-project-context-pill"
            >
              <ProjectTile project={project} />
              <span className="truncate" title={project.name}>{project.name}</span>
            </span>
            <ReadOnlyBadge />
          </div>
          <h2 className="text-[28px] font-semibold leading-tight tracking-[-0.03em] text-[var(--fg,var(--foreground))]">
            {t("pm.title", { name: project.name })}
          </h2>
          <p className="mt-2.5 max-w-md text-center text-sm leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            {t("pm.subtitle", { name: project.name })}
          </p>
          <SuggestionGrid draftKey={draftKey} items={suggestions} />
        </div>
      )}
    />
  );
}
