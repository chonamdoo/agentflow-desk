import type { Project, Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Folder, FolderPlus, MessageSquare, Pin, Plus, Search } from "lucide-react";
import { useState } from "react";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { useSessionActions } from "@/lib/session-actions";
import {
  comparePinnedSessions,
  isActiveConversation,
  isSessionPinned,
} from "@/lib/session-filter";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useUiStore } from "@/stores/ui";

function PinnedProjectConversationRow({
  session,
  projectName,
}: {
  session: Session;
  projectName: string;
}) {
  const { t } = useI18n();
  const actions = useSessionActions(session);
  const title = session.title?.trim() || session.purpose;
  return (
    <div
      data-testid={`projects-pinned-row-${session.id}`}
      className="flex min-h-14 items-center gap-2 rounded-[var(--r-md)] px-2 transition-colors hover:bg-[var(--hov)]"
    >
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: session.id }}
        className="nara-focus-inset flex min-w-0 flex-1 items-center gap-3 self-stretch py-2"
      >
        <MessageSquare className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-[length:var(--t-title)] leading-snug font-medium text-[var(--fg)]">
            {title}
          </span>
          <span className="truncate text-[length:var(--t-ui)] leading-snug text-[var(--fg3)]">{projectName}</span>
        </span>
      </Link>
      <button
        type="button"
        data-testid={`projects-pinned-unpin-${session.id}`}
        aria-label={`${title} ${t("nav.unpinConversation")}`}
        disabled={actions.pinPending}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          actions.togglePin();
        }}
        className="nara-focus-inset flex size-11 shrink-0 items-center justify-center rounded-[var(--r-md)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40"
      >
        <Pin className="size-4 fill-current" aria-hidden="true" />
      </button>
    </div>
  );
}

function ProjectListRow({ project, count }: { project: Project; count: number }) {
  const { t } = useI18n();
  return (
    <Link
      to="/projects/$projectId"
      params={{ projectId: project.id }}
      data-testid={`projects-list-item-${project.id}`}
      className="nara-focus-inset flex min-h-12 items-center gap-3 rounded-[var(--r-md)] px-2 py-2 transition-colors hover:bg-[var(--hov)] max-md:min-h-14"
    >
      <Folder className="size-5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-[length:var(--t-body)] leading-snug font-medium text-[var(--fg)] max-md:text-[length:var(--t-title)]">
          {project.name}
        </span>
        <span className="truncate text-[length:var(--t-ui)] leading-snug text-[var(--fg3)] tabular-nums">
          {t("project.activeCount", { count })}
        </span>
      </span>
      {count > 0 && (
        <span className="shrink-0 text-[length:var(--t-ui)] font-semibold text-[var(--needs)] tabular-nums">
          {count}
        </span>
      )}
    </Link>
  );
}

export function ProjectsListPage() {
  const { lang, t } = useI18n();
  const { phone } = useViewport();
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);
  const [query, setQuery] = useState("");
  const allProjects = useSnapshotData((s) => s.projects, []);
  const activeProjects = allProjects.filter((p) => !p.archivedAt);
  const archivedProjects = allProjects.filter((p) => Boolean(p.archivedAt));
  const sessions = useSnapshotData((s) => s.sessions, []);
  const projectNames = new Map(activeProjects.map((p) => [p.id, p.name]));

  const term = query.trim().toLowerCase();
  const matchesQuery = (p: Project) =>
    !term ||
    p.name.toLowerCase().includes(term) ||
    (p.path ?? "").toLowerCase().includes(term);

  const visibleProjects = activeProjects.filter(matchesQuery);
  const pinnedProjects = visibleProjects.filter((p) => p.pinned);
  const recentProjects = visibleProjects.filter((p) => !p.pinned);
  const visibleArchived = archivedProjects.filter(matchesQuery);

  const activeConversations = sessions.filter(isActiveConversation);
  const matchesSessionQuery = (s: Session) => {
    if (!term) return true;
    const title = (s.title?.trim() || s.purpose).toLowerCase();
    const projectName = (s.projectId ? (projectNames.get(s.projectId) ?? "") : "").toLowerCase();
    return title.includes(term) || projectName.includes(term);
  };
  const pinnedConversations = activeConversations
    .filter(isSessionPinned)
    .filter((session) => Boolean(session.projectId && projectNames.has(session.projectId)))
    .filter(matchesSessionQuery)
    .sort(comparePinnedSessions);
  const waitingPinned = pinnedConversations.filter((s) => s.status === "waiting");
  const runningPinned = pinnedConversations.filter(
    (s) => s.status === "running" || s.status === "starting",
  );
  const shownIds = new Set([...waitingPinned, ...runningPinned].map((s) => s.id));
  const otherPinned = pinnedConversations.filter((s) => !shownIds.has(s.id));
  const hasAnySearchMatch =
    pinnedConversations.length > 0 ||
    pinnedProjects.length > 0 ||
    recentProjects.length > 0 ||
    visibleArchived.length > 0;

  const countsByProject = new Map<string, number>();
  for (const s of activeConversations) {
    if (s.projectId && projectNames.has(s.projectId)) {
      countsByProject.set(s.projectId, (countsByProject.get(s.projectId) ?? 0) + 1);
    }
  }

  return (
    <div
      data-testid="projects-list-page"
      className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--bg)]"
    >
      <header
        data-mobile-topbar="true"
        className={cn(
          "flex shrink-0 items-center gap-1 bg-[var(--bg)] px-2",
          phone ? "h-12" : "h-[52px] md:pr-3 md:pl-6",
        )}
      >
        <MobileNavButton className="ml-0" />
        {phone ? (
          <>
            <h1 className="sr-only">{t("nav.projects")}</h1>
            <div className="flex h-11 min-w-0 flex-1 items-center gap-2 rounded-[var(--r-xl)] bg-[var(--s1)] px-3 transition-colors focus-within:bg-[var(--s2)]">
              <Search className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={lang === "ko" ? "프로젝트 검색" : "Search projects"}
                aria-label={t("nav.projects")}
                className="min-w-0 flex-1 bg-transparent text-[length:var(--t-body)] text-[var(--fg)] placeholder:text-[var(--fg3)] outline-none"
              />
            </div>
          </>
        ) : (
          <h1 className="min-w-0 flex-1 truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
            {t("nav.projects")}
          </h1>
        )}
        <Button
          type="button"
          variant="ghost"
          size="icon"
          data-testid="projects-list-add-btn"
          className="size-11 shrink-0 text-[var(--fg3)]"
          aria-label={t("nav.addProject")}
          onClick={() => openAddProject(true)}
        >
          <Plus className="size-5" aria-hidden="true" />
        </Button>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin pb-[var(--s8u)]">
        <div className={cn("mx-auto flex w-full max-w-[680px] flex-col gap-6", phone ? "px-2 pt-2" : "px-6 pt-3")}>
          {!phone && (
            <div className="flex h-10 items-center gap-3 rounded-[var(--r-md)] bg-[var(--well)] px-3 transition-colors focus-within:bg-[var(--s2)]">
              <Search className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={lang === "ko" ? "이름이나 경로로 찾기" : "Search by name or path"}
                aria-label={lang === "ko" ? "이름이나 경로로 찾기" : "Search by name or path"}
                className="min-w-0 flex-1 bg-transparent text-[length:var(--t-body)] text-[var(--fg)] placeholder:text-[var(--fg4)] outline-none"
              />
            </div>
          )}

          {waitingPinned.length > 0 && (
            <section className="flex flex-col gap-0.5">
              <div className="flex min-h-7 items-center px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg3)]">
                {lang === "ko" ? "확인 필요" : "Needs attention"}
              </div>
              {waitingPinned.map((session) => (
                <PinnedProjectConversationRow
                  key={session.id}
                  session={session}
                  projectName={projectNames.get(session.projectId ?? "") ?? ""}
                />
              ))}
            </section>
          )}

          {runningPinned.length > 0 && (
            <section className="flex flex-col gap-0.5">
              <div className="flex min-h-7 items-center px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg3)]">
                {lang === "ko" ? "진행 중" : "In progress"}
              </div>
              {runningPinned.map((session) => (
                <PinnedProjectConversationRow
                  key={session.id}
                  session={session}
                  projectName={projectNames.get(session.projectId ?? "") ?? ""}
                />
              ))}
            </section>
          )}

          {otherPinned.length > 0 && (
            <section
              aria-label={t("nav.pinnedConversations")}
              data-testid="projects-pinned-conversations-section"
              className="flex flex-col gap-0.5"
            >
              <div className="flex min-h-7 items-center px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg3)]">
                {`${t("nav.pinned")} · ${otherPinned.length}`}
              </div>
              {otherPinned.map((session) => (
                <PinnedProjectConversationRow
                  key={session.id}
                  session={session}
                  projectName={projectNames.get(session.projectId ?? "") ?? ""}
                />
              ))}
            </section>
          )}

          {term && !hasAnySearchMatch ? (
            <div
              data-testid="projects-search-empty"
              className="px-2 py-8 text-[length:var(--t-body)] text-[var(--fg3)]"
            >
              {lang === "ko" ? "찾은 프로젝트가 없어요." : "No matching projects."}
            </div>
          ) : activeProjects.length === 0 ? (
            <div
              data-testid="projects-list-empty"
              className="flex flex-col items-start gap-3 px-2 py-8"
            >
              <p className="text-[length:var(--t-body)] text-[var(--fg3)]">{t("nav.emptyProjects")}</p>
              <Button
                type="button"
                size="sm"
                data-testid="projects-list-empty-add"
                className="min-h-11 px-4"
                onClick={() => openAddProject(true)}
              >
                <FolderPlus className="size-4" aria-hidden="true" />
                <span>{t("nav.addFirstProject")}</span>
              </Button>
            </div>
          ) : (
            <div data-testid="projects-list" className="flex flex-col gap-6">
              {pinnedProjects.length > 0 && (
                <section aria-label={t("nav.pinnedProjects")} className="flex flex-col gap-0.5">
                  <div className="flex min-h-7 items-center px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg3)]">
                    {t("nav.pinnedProjects")}
                  </div>
                  {pinnedProjects.map((project) => (
                    <ProjectListRow
                      key={project.id}
                      project={project}
                      count={countsByProject.get(project.id) ?? 0}
                    />
                  ))}
                </section>
              )}

              {recentProjects.length > 0 && (
                <section
                  aria-label={t("nav.projects")}
                  data-testid="projects-list-section"
                  className="flex flex-col gap-0.5"
                >
                  <div className="flex min-h-7 items-center px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg3)]">
                    {lang === "ko" ? "최근" : "Recent"}
                  </div>
                  {recentProjects.map((project) => (
                    <ProjectListRow
                      key={project.id}
                      project={project}
                      count={countsByProject.get(project.id) ?? 0}
                    />
                  ))}
                </section>
              )}
            </div>
          )}

          {visibleArchived.length > 0 && (
            <section className="flex flex-col gap-0.5">
              <div className="flex min-h-7 items-center px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg3)]">
                {lang === "ko" ? "보관한 프로젝트" : "Archived"}
              </div>
              {visibleArchived.map((project) => (
                <ProjectListRow key={project.id} project={project} count={0} />
              ))}
            </section>
          )}
        </div>
      </div>
    </div>
  );
}
