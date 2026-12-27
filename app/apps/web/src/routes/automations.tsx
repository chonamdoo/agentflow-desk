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
import { useI18n } from "@/lib/i18n";
import { useProject, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PageHeader } from "./page-header";

export type AutomationsTab = "automations" | "runs" | "templates";

export function AutomationsPage({ projectId, tab }: { projectId: string; tab: AutomationsTab }) {
  const { lang: language } = useI18n();
  const isKo = language === "ko";
  const project = useProject(projectId);
  const navigate = useNavigate();
  const { data, isSuccess } = useAutomations(projectId);
  const hostMode = useSnapshotData((s) => s.hostMode ?? "normal", "normal");
  const bootHold = hostMode === "boot-hold";
  if (!project) return null;
  const on = data?.automations.filter((i) => i.states[0]?.enabled).length;
  const tabs: { id: AutomationsTab; label: string }[] = [
    { id: "automations", label: isKo ? "자동화" : "Automations" },
    { id: "runs", label: isKo ? "실행 기록" : "Runs" },
    { id: "templates", label: isKo ? "템플릿" : "Templates" },
  ];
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
            <Workflow className="size-3.5 ink3" /> {isKo ? "자동화" : "Automations"}
          </span>
        }
        meta={
          !isSuccess
            ? null
            : isKo
              ? `${data.automations.length}개 중 ${on}개 켜짐`
              : `${on} of ${data.automations.length} on`
        }
        actions={
          <>
            <ExportAllButton projectId={projectId} />
            <ImportDialog projectId={projectId} />
            <Button size="sm" variant="action" className="btn action sm" asChild>
              <Link to="/projects/$projectId/automations/new" params={{ projectId }}>
                <Plus /> {isKo ? "새 자동화" : "New automation"}
              </Link>
            </Button>
          </>
        }
      />
      <div
        className="flex shrink-0 items-end gap-0.5 overflow-x-auto px-4 shadow-[inset_0_-1px_0_var(--line)] sm:px-6"
        role="tablist"
      >
        {tabs.map((t) => (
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
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
        <div className="mx-auto w-full max-w-280 px-4 pt-5 pb-[var(--s8u)] sm:px-6">
          {bootHold && (
            <div
              data-testid="automations-boothold-banner"
              className="mb-4 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_38%,transparent)] bg-[color-mix(in_oklch,var(--needs)_12%,transparent)] px-4 py-2.5 t-2xs text-[var(--needs)]"
            >
              {isKo
                ? "재개 대기(boot-hold) 상태입니다. 호스트를 재개하기 전까지 예약·수동 실행이 잠겨 있습니다."
                : "Host is in boot-hold mode. Scheduled and manual runs are paused until resumed."}
            </div>
          )}
          {tab === "templates" ? (
            <TemplatesGallery projectId={projectId} />
          ) : tab === "runs" ? (
            <RunsTable projectId={projectId} />
          ) : (
            <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)]">
              <AutomationsPanel projectId={projectId} />
              <aside>
                <SectionLabel className="mb-3 t-title font-semibold text-fg normal-case">
                  {isKo ? "예정된 실행" : "Next"}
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
