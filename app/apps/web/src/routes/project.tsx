import { isFactoryMode } from "@codeden/contracts";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  Bot,
  FileText,
  FolderGit2,
  GitBranch,
  MessageSquarePlus,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { AfCardList } from "@/components/af/af-card-list";
import { AfHoldBanner, AfHoldButton } from "@/components/af/af-hold-banner";
import { AfKitInstallButton } from "@/components/af/af-kit-install-button";
import { AfRunPanel } from "@/components/af/af-run-panel";
import { AfScopeHeaderBadge, resolveAfScopeHeader } from "@/components/af/af-scope-badge";
import { AutomationsPanel } from "@/components/automations/automations-panel";
import { SectionLabel } from "@/components/common/bits";
import { AutonomyModeButton } from "@/components/factory/autonomy-dialog";
import { OpenFactoryViewButton } from "@/components/factory/factory-actions";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { ProjectGithub } from "@/components/github/project-github";
import { ArchivedSessionsList, SessionsList } from "@/components/project/lists";
import { NowNext } from "@/components/project/now-next";
import { ProjectExecution } from "@/components/project/project-execution";
import { ProjectSettings } from "@/components/project/project-settings";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { Button } from "@/components/ui/button";
import { ProjectSpendCard } from "@/components/usage/project-spend-card";
import { useProjectStatus } from "@/lib/orchestration";
import { useSnapshot } from "@/lib/queries";
import { activeSessions, type SessionView, sessionCounts } from "@/lib/session-filter";
import { cn } from "@/lib/utils";
import { PageHeader } from "./page-header";

export type ProjectTab = "overview" | "github" | "settings";

const TAB_LABELS: Record<ProjectTab, string> = {
  overview: "Overview",
  github: "GitHub",
  settings: "Settings",
};

type ProjectSearch = { tab?: ProjectTab; archived?: boolean };

/** Project home: Now / Next, factory panel, sessions and automations, and GitHub (§8.4, §9). */
export function ProjectPage({
  projectId,
  tab,
  sessionView = "active",
}: {
  projectId: string;
  tab: ProjectTab;
  /** Active sessions, or the archived ones (the sidebar's "N archived" row opens these). */
  sessionView?: SessionView;
}) {
  const { data } = useSnapshot();
  const navigate = useNavigate();
  const { work } = useProjectStatus(projectId);
  const sessionsRef = useRef<HTMLElement>(null);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  const showArchived = sessionView === "archived";
  useEffect(() => {
    if (showArchived) sessionsRef.current?.scrollIntoView({ block: "start" });
  }, [showArchived]);
  const normPath = (p?: string | null) => (p || "").replace(/\\/g, "/").replace(/\/+$/, "");
  const project =
    data?.projects.find((p) => p.id === projectId) ??
    data?.projects.find((p) => {
      const afProj = data.af?.projects?.find((af) => af.id === projectId);
      return Boolean(afProj && normPath(p.path) === normPath(afProj.path));
    });
  if (!data || !project) return null;
  const counts = sessionCounts(data, projectId);
  const active = activeSessions(data.sessions, projectId);
  const factory = isFactoryMode(project.autonomyMode);
  const titleOf = (id: string | null) => data.sessions.find((s) => s.id === id)?.title ?? null;
  const go = (search: ProjectSearch) =>
    void navigate({ to: "/projects/$projectId", params: { projectId }, search, replace: true });
  const tabSearch: ProjectSearch = {
    ...(tab === "overview" ? {} : { tab }),
    ...(showArchived ? { archived: true } : {}),
  };

  const afProject = data.af?.projects?.find(
    (p) =>
      p.id === projectId || Boolean(project?.path && normPath(p.path) === normPath(project.path)),
  );
  const effectiveAfProjId = afProject?.id ?? projectId;
  const kit = afProject?.kit;
  const runs =
    afProject?.runs ??
    data.af?.runs?.filter((r) => r.project === effectiveAfProjId || r.project === projectId) ??
    [];
  const selectedRun = selectedRunId ? runs.find((r) => r.run === selectedRunId) : null;
  const scopeHeaderInfo = resolveAfScopeHeader(data.af, afProject, runs, selectedRun);

  return (
    <>
      <PageHeader
        icon={<ProjectTile project={project} className="size-5 text-2xs" />}
        title={project.name}
        badges={<AfScopeHeaderBadge info={scopeHeaderInfo} />}
        meta={
          <span className="flex items-center gap-2">
            {project.kind === "github" ? (
              <span className="flex items-center gap-1" data-testid="project-github-repo">
                <GitBranch className="size-3" /> {project.github.owner}/{project.github.repo}
                {project.remoteWarning && (
                  <button
                    type="button"
                    onClick={() => go({ tab: "github" })}
                    title="The folder no longer has this GitHub remote on origin"
                    aria-label="GitHub remote missing"
                    className="text-status-waiting"
                  >
                    <AlertTriangle className="size-3" />
                  </button>
                )}
              </span>
            ) : (
              <span className="flex items-center gap-1">
                <FolderGit2 className="size-3" /> Local folder
              </span>
            )}
            <AutonomyModeButton project={project} />
            {kit && (
              <span className="flex items-center gap-1.5 ml-2 border-l border-border/40 pl-2">
                <span
                  data-testid="af-kit-version"
                  className="font-mono text-2xs text-muted-foreground"
                >
                  {kit.version === null ? "엔진 없음" : `kit v${kit.version}`}
                </span>
                {kit.differs_from_machine && (
                  <span
                    data-testid="af-kit-differs"
                    className="rounded-full border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_38%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_14%,transparent)] px-2 py-0.5 text-3xs font-medium text-[var(--needs,var(--status-waiting))]"
                  >
                    업데이트 필요
                  </span>
                )}
                <AfKitInstallButton projectId={effectiveAfProjId} testId="af-kit-install" />
              </span>
            )}
          </span>
        }
        actions={
          <>
            <AfHoldButton projectId={effectiveAfProjId} />
            {factory && <OpenFactoryViewButton projectId={projectId} />}
            <Button size="sm" variant="ghost" asChild>
              <Link to="/projects/$projectId/vision" params={{ projectId }}>
                <FileText /> Vision
              </Link>
            </Button>
            <Button size="sm" variant="outline" asChild>
              <Link to="/projects/$projectId/pm" params={{ projectId }}>
                <Bot /> Talk to the PM
              </Link>
            </Button>
            <Button
              size="sm"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              asChild
            >
              <Link to="/projects/$projectId/new" params={{ projectId }}>
                <MessageSquarePlus /> New session
              </Link>
            </Button>
          </>
        }
      />
      <div
        className="flex h-10 shrink-0 items-end gap-5 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/50 px-6"
        role="tablist"
      >
        {(["overview", "github", "settings"] as const).map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={tab === t}
            onClick={() => go(t === "overview" ? {} : { tab: t })}
            className={cn(
              "-mb-px border-b-2 border-transparent pb-2 text-[13px] font-medium text-[var(--fg3,var(--muted-foreground))] transition-colors hover:text-[var(--fg,var(--foreground))]",
              tab === t &&
                "border-[var(--ember,var(--primary))] text-[var(--fg,var(--foreground))]",
            )}
          >
            {TAB_LABELS[t]}
          </button>
        ))}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
        <div className="mx-auto w-full max-w-6xl space-y-8 px-6 py-6">
          <AfHoldBanner projectId={effectiveAfProjId} />
          {tab === "github" ? (
            <ProjectGithub project={project} />
          ) : tab === "settings" ? (
            <div className="max-w-3xl">
              <ProjectSettings project={project} />
              <ProjectExecution project={project} />
            </div>
          ) : (
            <>
              <NowNext work={work} projectId={projectId} titleOf={titleOf} />
              <section className="space-y-3" aria-label="AgentFlow Cards">
                <div className="flex items-center justify-between">
                  <SectionLabel>AgentFlow 작업 (Cards)</SectionLabel>
                </div>
                <AfCardList
                  key={effectiveAfProjId}
                  projectId={effectiveAfProjId}
                  selectedRunId={selectedRunId}
                  onSelectRun={setSelectedRunId}
                />
                {selectedRun && (
                  <AfRunPanel run={selectedRun} onClose={() => setSelectedRunId(null)} />
                )}
              </section>
              {factory && <FactoryPanel project={project} />}
              <ProjectSpendCard projectId={projectId} />
              <section ref={sessionsRef} className="scroll-mt-6" aria-label="Sessions">
                <div className="mb-2 flex items-center gap-3">
                  <SectionLabel>Sessions</SectionLabel>
                  <div
                    className="inline-flex items-center gap-0.5 rounded-full border border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))] p-[3px]"
                    role="tablist"
                    aria-label="Show"
                  >
                    {(["active", "archived"] as const).map((view) => (
                      <button
                        key={view}
                        type="button"
                        role="tab"
                        aria-selected={sessionView === view}
                        onClick={() => {
                          const { archived: _archived, ...rest } = tabSearch;
                          go(view === "archived" ? { ...rest, archived: true } : rest);
                        }}
                        className={cn(
                          "rounded-full px-2.5 py-0.5 text-2xs font-medium text-[var(--fg3,var(--muted-foreground))] transition-all hover:text-[var(--fg,var(--foreground))]",
                          sessionView === view &&
                            "bg-[var(--s2,var(--card))] text-[var(--fg,var(--foreground))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/22%)]",
                        )}
                      >
                        {view === "active" ? "Active" : "Archived"} · {counts[view]}
                      </button>
                    ))}
                  </div>
                </div>
                {showArchived ? (
                  <ArchivedSessionsList projectId={projectId} />
                ) : active.length > 0 ? (
                  <SessionsList sessions={active} />
                ) : (
                  <div
                    className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))] px-4 py-6 text-center text-xs text-[var(--fg3,var(--muted-foreground))]"
                    data-testid="sessions-empty"
                  >
                    <p>
                      No active sessions. A session is one agent working on one task, in its own
                      worktree and branch.
                    </p>
                    <Button
                      size="sm"
                      className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                      asChild
                    >
                      <Link to="/projects/$projectId/new" params={{ projectId }}>
                        <MessageSquarePlus /> Start a session
                      </Link>
                    </Button>
                  </div>
                )}
              </section>
              <section id="automations">
                <div className="mb-2 flex items-center gap-2">
                  <SectionLabel>Automations</SectionLabel>
                  <Link
                    to="/projects/$projectId/automations"
                    params={{ projectId }}
                    className="ml-auto text-2xs text-muted-foreground hover:text-foreground"
                  >
                    Manage, runs and templates →
                  </Link>
                </div>
                <AutomationsPanel projectId={projectId} compact />
              </section>
            </>
          )}
        </div>
      </div>
    </>
  );
}
