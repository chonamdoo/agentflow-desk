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
import { type CSSProperties, useEffect, useRef, useState } from "react";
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
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useProjectStatus } from "@/lib/orchestration";
import { useSnapshot } from "@/lib/queries";
import { activeSessions, type SessionView, sessionCounts } from "@/lib/session-filter";
import { PageHeader } from "./page-header";

export type ProjectTab = "overview" | "github" | "settings";

const TAB_LABEL_KEYS: Record<ProjectTab, MessageKey> = {
  overview: "project.tab.overview",
  github: "project.tab.github",
  settings: "project.tab.settings",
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
  const { t } = useI18n();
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
                    title={t("project.remoteMissingTitle")}
                    aria-label={t("project.remoteMissingAria")}
                    className="text-status-waiting"
                  >
                    <AlertTriangle className="size-3" />
                  </button>
                )}
              </span>
            ) : (
              <span className="flex items-center gap-1">
                <FolderGit2 className="size-3" /> {t("project.localFolder")}
              </span>
            )}
            <AutonomyModeButton project={project} />
            {kit && (
              <span className="ml-2 flex items-center gap-1.5 border-l border-[var(--line)] pl-2">
                <span
                  data-testid="af-kit-version"
                  className="chip t-3xs py-0.5 font-mono text-[var(--fg3)]"
                >
                  {kit.version === null ? "엔진 없음" : `kit v${kit.version}`}
                </span>
                {kit.differs_from_machine && (
                  <span
                    data-testid="af-kit-differs"
                    data-tone=""
                    style={{ "--tone": "var(--needs)" } as CSSProperties}
                    className="chip t-3xs py-0.5 font-medium"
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
                <FileText /> {t("project.vision")}
              </Link>
            </Button>
            <Button size="sm" variant="outline" asChild>
              <Link to="/projects/$projectId/pm" params={{ projectId }}>
                <Bot /> {t("project.talkToPm")}
              </Link>
            </Button>
            <Button
              size="sm"
              className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
              asChild
            >
              <Link to="/projects/$projectId/new" params={{ projectId }}>
                <MessageSquarePlus /> {t("project.newSession")}
              </Link>
            </Button>
          </>
        }
      />
      <div className="flex shrink-0 items-center border-b border-[var(--line)] bg-[var(--s1)]/60 px-6 py-2">
        <div className="seg" role="tablist" aria-label={t("project.sectionsAria")}>
          {(["overview", "github", "settings"] as const).map((tabId) => (
            <button
              key={tabId}
              type="button"
              role="tab"
              aria-selected={tab === tabId}
              className={
                tab === tabId
                  ? "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]"
                  : undefined
              }
              onClick={() => go(tabId === "overview" ? {} : { tab: tabId })}
            >
              {t(TAB_LABEL_KEYS[tabId])}
            </button>
          ))}
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
        <div className="mx-auto w-full max-w-[1120px] space-y-8 px-6 py-6">
          <AfHoldBanner projectId={effectiveAfProjId} />
          {tab === "github" ? (
            <ProjectGithub project={project} />
          ) : tab === "settings" ? (
            <div className="max-w-3xl space-y-6">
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
              <section ref={sessionsRef} className="scroll-mt-6" aria-label={t("project.sessions")}>
                <div className="mb-3 flex flex-wrap items-center gap-3">
                  <SectionLabel>{t("project.sessions")}</SectionLabel>
                  <div className="seg" role="tablist" aria-label={t("project.showAria")}>
                    {(["active", "archived"] as const).map((view) => (
                      <button
                        key={view}
                        type="button"
                        role="tab"
                        aria-selected={sessionView === view}
                        className={
                          sessionView === view
                            ? "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]"
                            : undefined
                        }
                        onClick={() => {
                          const { archived: _archived, ...rest } = tabSearch;
                          go(view === "archived" ? { ...rest, archived: true } : rest);
                        }}
                      >
                        {view === "active"
                          ? t("project.activeCount", { count: counts[view] })
                          : t("project.archivedCount", { count: counts[view] })}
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
                    className="flex flex-col items-center gap-3 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-4 py-6 text-center text-xs text-[var(--fg3)]"
                    data-testid="sessions-empty"
                  >
                    <p>{t("project.noActiveSessions")}</p>
                    <Button
                      size="sm"
                      className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
                      asChild
                    >
                      <Link to="/projects/$projectId/new" params={{ projectId }}>
                        <MessageSquarePlus /> {t("project.startSession")}
                      </Link>
                    </Button>
                  </div>
                )}
              </section>
              <section id="automations">
                <div className="mb-2 flex items-center gap-2">
                  <SectionLabel>{t("project.automations")}</SectionLabel>
                  <Link
                    to="/projects/$projectId/automations"
                    params={{ projectId }}
                    className="ml-auto text-2xs text-[var(--ember)] hover:underline"
                  >
                    {t("project.manageAutomations")}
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
