import { Link, useNavigate } from "@tanstack/react-router";
import { Plus, Workflow } from "lucide-react";
import { AutomationsPanel } from "@/components/automations/automations-panel";
import { ExportAllButton } from "@/components/automations/export-menu";
import { ImportDialog } from "@/components/automations/import-dialog";
import { RunsTable } from "@/components/automations/runs-table";
import { TemplatesGallery } from "@/components/automations/templates-gallery";
import { SectionLabel } from "@/components/common/bits";
import { NextRuns } from "@/components/project/now-next";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { Button } from "@/components/ui/button";
import { useAutomations } from "@/lib/automations";
import { useProject } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PageHeader } from "./page-header";

export type AutomationsTab = "automations" | "runs" | "templates";

const TABS: { id: AutomationsTab; label: string }[] = [
  { id: "automations", label: "Automations" },
  { id: "runs", label: "Runs" },
  { id: "templates", label: "Templates" },
];

export function AutomationsPage({ projectId, tab }: { projectId: string; tab: AutomationsTab }) {
  const project = useProject(projectId);
  const navigate = useNavigate();
  const { data } = useAutomations(projectId);
  if (!project) return null;
  const on = data?.automations.filter((i) => i.states[0]?.enabled).length ?? 0;
  const go = (t: AutomationsTab) =>
    void navigate({
      to: "/projects/$projectId/automations",
      params: { projectId },
      search: t === "automations" ? {} : { tab: t },
      replace: true,
    });

  return (
    <>
      <PageHeader
        icon={<ProjectTile project={project} className="size-5 text-2xs" />}
        title={
          <span className="flex items-center gap-1.5">
            {project.name} <span className="ink4">/</span>
            <Workflow className="size-3.5 ink3" /> Automations
          </span>
        }
        meta={`${on} of ${data?.automations.length ?? 0} on`}
        actions={
          <>
            <ExportAllButton projectId={projectId} />
            <ImportDialog projectId={projectId} />
            <Button size="sm" variant="action" className="btn action sm" asChild>
              <Link to="/projects/$projectId/automations/new" params={{ projectId }}>
                <Plus /> New automation
              </Link>
            </Button>
          </>
        }
      />
      <div
        className="flex shrink-0 items-end gap-0.5 overflow-x-auto px-4 shadow-[inset_0_-1px_0_var(--line)] sm:px-6"
        role="tablist"
      >
        {TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            aria-selected={tab === t.id}
            onClick={() => go(t.id)}
            className={cn(
              "px-3.5 py-2.5 t-ui text-fg3 transition-colors hover:text-fg",
              tab === t.id && "font-semibold text-fg shadow-[inset_0_-2px_0_var(--ember)]",
            )}
          >
            {t.label}
          </button>
        ))}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
        <div className="mx-auto w-full max-w-[1120px] px-4 py-5 sm:px-6">
          {tab === "templates" ? (
            <TemplatesGallery projectId={projectId} />
          ) : tab === "runs" ? (
            <RunsTable projectId={projectId} />
          ) : (
            <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)]">
              <AutomationsPanel projectId={projectId} />
              <aside>
                <SectionLabel className="mb-3 t-title font-semibold text-fg normal-case">
                  Next
                </SectionLabel>
                <NextRuns projectId={projectId} />
              </aside>
            </div>
          )}
        </div>
      </div>
    </>
  );
}
