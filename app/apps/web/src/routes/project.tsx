import { isFactoryMode } from "@codeden/contracts";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  CalendarClock,
  FileText,
  FolderGit2,
  FolderX,
  GitBranch,
  MessageSquarePlus,
  PanelRightClose,
  PanelRightOpen,
  Settings2,
} from "lucide-react";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { AfCardList } from "@/components/af/af-card-list";
import { AfHoldBanner, AfHoldButton } from "@/components/af/af-hold-banner";
import { AfKitInstallButton } from "@/components/af/af-kit-install-button";
import { AfRunPanel } from "@/components/af/af-run-panel";
import { AfScopeHeaderBadge, resolveAfScopeHeader } from "@/components/af/af-scope-badge";
import { AutomationsPanel } from "@/components/automations/automations-panel";
import { EmptyState, SectionLabel } from "@/components/common/bits";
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
import { PmPage } from "./pm";

export type ProjectTab = "chat" | "work" | "overview" | "github" | "settings";

type PrimaryProjectTab = "chat" | "work";

const PRIMARY_TAB_LABEL_KEYS: Record<PrimaryProjectTab, MessageKey> = {
  chat: "project.tab.chat",
  work: "project.tab.work",
};

type ProjectSearch = { tab?: ProjectTab; archived?: boolean };

function normalizePrimaryTab(tab: ProjectTab): PrimaryProjectTab {
  if (tab === "chat") return "chat";
  return "work";
}

export function ProjectPage({
  projectId,
  tab,
  sessionView = "active",
}: {
  projectId: string;
  tab: ProjectTab;
  sessionView?: SessionView;
}) {
  const { data } = useSnapshot();
  const navigate = useNavigate();
  const { t } = useI18n();
  const { work } = useProjectStatus(projectId);
  const sessionsRef = useRef<HTMLElement>(null);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const showArchived = sessionView === "archived";
  const isSettingsView = tab === "settings";
  const primaryTab = normalizePrimaryTab(tab);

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
  if (!data) return null;
  if (!project) {
    return (
      <div className="flex min-h-0 flex-1 flex-col" data-testid="project-not-found">
        <EmptyState
          icon={<FolderX />}
          title={t("newSession.notFoundTitle")}
          className="flex-1"
          action={
            <Button size="sm" variant="outline" asChild>
              <Link to="/">{t("nav.home")}</Link>
            </Button>
          }
        >
          {t("newSession.notFoundBody")}
        </EmptyState>
      </div>
    );
  }

  const counts = sessionCounts(data, projectId);
  const active = activeSessions(data.sessions, projectId);
  const factory = isFactoryMode(project.autonomyMode);
  const titleOf = (id: string | null) => data.sessions.find((s) => s.id === id)?.title ?? null;
  const go = (search: ProjectSearch) =>
    void navigate({ to: "/projects/$projectId", params: { projectId }, search });
  const tabSearch: ProjectSearch = {
    ...(primaryTab === "chat" ? {} : { tab: "work" }),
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

  const handleSelectRun = (runId: string | null) => {
    setSelectedRunId(runId);
    setDrawerOpen(Boolean(runId));
  };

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
                    onClick={() => go({ tab: "work" })}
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
          </span>
        }
        actions={
          <>
            <AfHoldButton projectId={effectiveAfProjId} />
            {factory && <OpenFactoryViewButton projectId={projectId} />}
            <Button
              size="sm"
              variant={isSettingsView ? "secondary" : "ghost"}
              data-testid="project-settings-btn"
              onClick={() => go(isSettingsView ? {} : { tab: "settings" })}
            >
              <Settings2 /> {t("project.settingsBtn")}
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

      <div className="flex shrink-0 items-center gap-2 overflow-x-auto border-b border-[var(--line)] bg-[var(--s1)]/60 px-3 py-2 scroll-thin sm:px-6">
        <div
          className="seg shrink-0"
          role="tablist"
          aria-label={t("project.sectionsAria")}
          data-testid="project-tabs"
        >
          {(["chat", "work"] as const).map((tabId) => {
            const selected = !isSettingsView && primaryTab === tabId;
            return (
              <button
                key={tabId}
                type="button"
                role="tab"
                data-testid={`project-tab-${tabId}`}
                aria-selected={selected}
                className={
                  selected
                    ? "ds-press bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line),var(--lift-1)]"
                    : "ds-press"
                }
                onClick={() => go(tabId === "chat" ? {} : { tab: "work" })}
              >
                {t(PRIMARY_TAB_LABEL_KEYS[tabId])}
              </button>
            );
          })}
        </div>

        <nav className="flex shrink-0 items-center gap-1" aria-label={project.name}>
          {(["overview", "archive", "github", "settings"] as const).map((view) => {
            const current = view === "archive" ? showArchived : !showArchived && tab === view;
            return (
              <Button
                key={view}
                type="button"
                size="sm"
                className="pointer-coarse:min-h-11"
                variant={current ? "secondary" : "ghost"}
                aria-current={current ? "page" : undefined}
                data-testid={`project-open-${view}`}
                onClick={() => go(view === "archive" ? { tab: "work", archived: true } : { tab: view })}
              >
                {t(`project.tab.${view}`)}
              </Button>
            );
          })}
        </nav>
        {!isSettingsView && primaryTab === "work" && !showArchived && tab !== "github" && (
          <Button
            size="xs"
            variant="outline"
            data-testid="project-work-drawer-toggle"
            onClick={() => setDrawerOpen((prev) => !prev)}
          >
            {drawerOpen ? (
              <PanelRightClose className="size-3.5" />
            ) : (
              <PanelRightOpen className="size-3.5" />
            )}
            <span>{drawerOpen ? "상세 서랍 닫기" : "상세 서랍"}</span>
          </Button>
        )}
      </div>

      {isSettingsView ? (
        <div
          className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin"
          data-testid="project-settings-view"
        >
          <div className="mx-auto w-full max-w-3xl space-y-6 px-6 pt-6 pb-14">
            <AfHoldBanner projectId={effectiveAfProjId} />
            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="outline" asChild>
                <Link to="/projects/$projectId/automations" params={{ projectId }}>
                  <CalendarClock className="size-3.5" /> {t("project.schedules")}
                </Link>
              </Button>
              <Button size="sm" variant="outline" asChild>
                <Link to="/projects/$projectId/vision" params={{ projectId }}>
                  <FileText className="size-3.5" /> {t("project.vision")}
                </Link>
              </Button>
              {kit && (
                <span className="ml-auto flex items-center gap-1.5">
                  <span
                    data-testid="af-kit-version"
                    className="chip t-3xs py-0.5 font-mono text-[var(--fg3)]"
                  >
                    {kit.version === null ? "엔진 없음" : `v${kit.version}`}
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
            </div>
            <h2 className="t-title">{t("project.tab.environment")}</h2>
            <ProjectSettings project={project} />
            <ProjectExecution project={project} />
            <section id="automations">
              <div className="mb-2 flex items-center gap-2">
                <SectionLabel>{t("project.schedules")}</SectionLabel>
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
            <ProjectSpendCard projectId={projectId} />
          </div>
        </div>
      ) : tab === "github" ? (
        <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
          <section className="mx-auto w-full max-w-4xl space-y-4 px-4 pt-6 pb-14" aria-label={t("project.tab.github")}>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h2 className="t-title [overflow-wrap:anywhere]">{project.name} · GitHub</h2>
              <Button asChild variant="outline">
                <Link to="/settings/$section" params={{ section: "github" }}>
                  {t("settings.nav.github")} · {t("settings.title")}
                </Link>
              </Button>
            </div>
            <ProjectGithub project={project} />
          </section>
        </div>
      ) : primaryTab === "chat" ? (
        <div className="flex min-h-0 flex-1 flex-col" data-testid="project-chat-view">
          <div className="px-6 pt-3">
            <AfHoldBanner projectId={effectiveAfProjId} />
          </div>
          <PmPage projectId={projectId} embedded />
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 overflow-hidden" data-testid="project-work-view">
          <div key={`${tab}-${sessionView}`} className="min-h-0 min-w-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
            <div className="mx-auto w-full max-w-[1120px] space-y-8 px-4 pt-6 pb-14 sm:px-6">
              <AfHoldBanner projectId={effectiveAfProjId} />
              {tab === "overview" && !showArchived && (
                <section className="card space-y-4 p-4" aria-label={t("project.tab.overview")} data-testid="project-overview">
                  <h2 className="t-title [overflow-wrap:anywhere]">{project.name}</h2>
                  <div className="flex flex-wrap items-center gap-2">
                    <Button variant="outline" onClick={() => go({ tab: "work" })}>
                      {t("project.activeCount", { count: counts.active })}
                    </Button>
                    <Button variant="outline" onClick={() => go({ tab: "work", archived: true })}>
                      {t("project.archivedCount", { count: counts.archived })}
                    </Button>
                  </div>
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
                    <Button asChild variant="secondary">
                      <Link to="/projects/$projectId/pm" params={{ projectId }}>{t("project.tab.pm")}</Link>
                    </Button>
                    <Button asChild variant="secondary">
                      <Link to="/projects/$projectId/vision" params={{ projectId }}>{t("project.tab.vision")}</Link>
                    </Button>
                    <Button variant="secondary" onClick={() => go({ tab: "settings" })}>
                      {t("project.tab.environment")}
                    </Button>
                    <Button asChild variant="secondary">
                      <Link to="/projects/$projectId/automations" params={{ projectId }}>{t("project.schedules")}</Link>
                    </Button>
                    <Button asChild variant="secondary">
                      <Link to="/agents" search={{ project: projectId }}>{t("settings.nav.agentConfig")}</Link>
                    </Button>
                    <Button asChild variant="secondary">
                      <Link to="/agents" search={{ project: projectId, tab: "mcp" }}>MCP</Link>
                    </Button>
                  </div>
                </section>
              )}
              {!showArchived && (
                <>
                  <NowNext work={work} projectId={projectId} titleOf={titleOf} />
                  <section className="space-y-3" aria-label={t("project.tab.work")}>
                    <SectionLabel>{t("project.tab.work")}</SectionLabel>
                    <AfCardList
                      key={effectiveAfProjId}
                      projectId={effectiveAfProjId}
                      selectedRunId={selectedRunId}
                      onSelectRun={handleSelectRun}
                    />
                  </section>
                  {factory && <FactoryPanel project={project} />}
                </>
              )}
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
                          go(
                            view === "archived"
                              ? { ...rest, tab: "work", archived: true }
                              : { ...rest, tab: "work" },
                          );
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
              {!showArchived && project.kind === "github" && <ProjectGithub project={project} />}
            </div>
          </div>

          {drawerOpen && !showArchived && (
            <section
              aria-label="작업 상세 서랍"
              data-testid="project-work-drawer"
              className="ds-drawer-enter flex min-h-0 w-[360px] shrink-0 flex-col gap-3 overflow-y-auto border-l border-[var(--line)] bg-[var(--s1)] p-4 pb-12 shadow-[var(--lift-2)] scroll-pb-12 scroll-thin max-lg:w-full max-lg:max-w-sm"
            >
              <Button variant="outline" className="lg:hidden" onClick={() => setDrawerOpen(false)}>
                <PanelRightClose className="size-4" /> 상세 서랍 닫기
              </Button>
              {selectedRun ? (
                <AfRunPanel
                  run={selectedRun}
                  projectId={effectiveAfProjId}
                  prs={afProject?.prs}
                  onClose={() => {
                    setSelectedRunId(null);
                    setDrawerOpen(false);
                  }}
                />
              ) : (
                <div className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] p-4 text-xs text-[var(--fg3)]">
                  <p className="font-medium text-[var(--fg)]">작업을 선택하세요</p>
                  <p>
                    목록에서 작업을 선택하면 워크트리, 변경 내용(Diff), 검증 상태와 머지·중단 제어가
                    여기에 표시됩니다.
                  </p>
                </div>
              )}
            </section>
          )}
        </div>
      )}
    </>
  );
}
