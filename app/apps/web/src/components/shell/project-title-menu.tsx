import type { Project } from "@codeden/contracts";
import { Link, useRouterState } from "@tanstack/react-router";
import { Check, ChevronDown } from "lucide-react";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";

const NO_PROJECTS: readonly Project[] = [];

export function ProjectTitleMenu({
  project,
  subLabel,
  className,
}: {
  readonly project: Project;
  readonly subLabel?: string;
  readonly className?: string;
}) {
  const { t } = useI18n();
  const projects = useSnapshotData<readonly Project[]>((s) => s.projects, NO_PROJECTS);
  const startingNew = useRouterState({
    select: (s) => /^\/projects\/[^/]+\/new\/?$/.test(s.location.pathname),
  });
  const choices = projects.filter((p) => !p.archivedAt || p.id === project.id);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          data-testid="project-title-menu"
          data-touch-target="true"
          title={t("ambient.projectMenuCurrent", { project: project.name })}
          aria-label={t("ambient.projectMenuCurrent", { project: project.name })}
          className={cn(
            "inline-flex h-[var(--sz-control-md)] max-w-64 shrink-0 items-center gap-[var(--s1u)] rounded-[var(--r-md)] px-[var(--s2u)] font-bold tracking-[-0.02em] text-[var(--fg)] transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] max-md:h-[var(--sz-control-lg)] pointer-coarse:h-[var(--sz-control-lg)]",
            className,
          )}
        >
          <span className="chat-head-project-row flex min-w-0 max-w-full items-center gap-[var(--s1u)]">
            <span data-project-name="true" className="min-w-0 truncate" title={project.name}>
              {project.name}
            </span>
            {subLabel ? (
              <span className="chat-head-project-status hidden shrink-0 whitespace-nowrap">
                · {subLabel}
              </span>
            ) : null}
            <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-[var(--fg3)]" />
          </span>
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        data-testid="project-title-menu-list"
        className="max-h-[60dvh] w-64 overflow-y-auto scroll-thin"
      >
        <DropdownMenuLabel>{t("ambient.projectMenu")}</DropdownMenuLabel>
        {choices.map((choice) => (
          <DropdownMenuItem key={choice.id} asChild>
            <Link
              to={
                startingNew && choice.id !== project.id
                  ? "/projects/$projectId/new"
                  : "/projects/$projectId"
              }
              params={{ projectId: choice.id }}
              aria-current={choice.id === project.id ? "true" : undefined}
              data-current={choice.id === project.id ? "true" : undefined}
              className="pointer-coarse:min-h-[var(--sz-control-lg)]"
            >
              <ProjectTile project={choice} />
              <span className="min-w-0 flex-1 truncate" title={choice.name}>
                {choice.name}
              </span>
              {choice.id === project.id ? <Check aria-hidden="true" /> : null}
            </Link>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
