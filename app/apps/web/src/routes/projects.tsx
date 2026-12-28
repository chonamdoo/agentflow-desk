import { isSideChatSession, type Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ChevronRight, Folder, FolderPlus, MessageSquare, Pin, PinOff, Plus, Search } from "lucide-react";
import { StatusDot } from "@/components/common/status-dot";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { Button } from "@/components/ui/button";
import { ageShort } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { isWorkTaskSession } from "@/lib/pm-work-tasks";
import { useSnapshotData } from "@/lib/queries";
import { useSessionActions } from "@/lib/session-actions";
import { comparePinnedSessions, isSessionPinned } from "@/lib/session-filter";
import { useUiStore } from "@/stores/ui";

function PinnedProjectConversationRow({
  session,
  projectName,
}: {
  session: Session;
  projectName: string;
}) {
  const { lang, t } = useI18n();
  const actions = useSessionActions(session);
  const title = session.title?.trim() || session.purpose;
  return (
    <div
      data-testid={`projects-pinned-row-${session.id}`}
      className="flex min-h-14 items-center gap-2 border-b border-line px-4 last:border-b-0"
    >
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: session.id }}
        className="nara-focus-inset flex min-w-0 flex-1 items-center gap-3 self-stretch py-2"
      >
        <StatusDot status={session.status} />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
            {title}
          </span>
          <span className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {projectName} · {ageShort(session.updatedAt, lang)}
          </span>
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
        <PinOff className="size-4" aria-hidden="true" />
      </button>
    </div>
  );
}

export function ProjectsListPage() {
  const { lang, t } = useI18n();
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);
  const projects = useSnapshotData((s) => s.projects, []).filter((p) => !p.archivedAt);
  const sessions = useSnapshotData((s) => s.sessions, []);
  const projectNames = new Map(projects.map((p) => [p.id, p.name]));

  const activeConversations = sessions.filter(
    (s) =>
      (s.role === "agent" || s.role === "pm") &&
      !s.archivedAt &&
      !isSideChatSession(s) &&
      !isWorkTaskSession(s),
  );
  const pinnedProjectConversations = activeConversations
    .filter((s) => isSessionPinned(s) && s.projectId && projectNames.has(s.projectId))
    .sort(comparePinnedSessions);
  const generalSessions = activeConversations
    .filter((s) => (!s.projectId || s.projectId.trim().length === 0) && !isSessionPinned(s))
    .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt));

  const countsByProject = new Map<string, number>();
  for (const s of activeConversations) {
    if (s.projectId && projectNames.has(s.projectId)) {
      countsByProject.set(s.projectId, (countsByProject.get(s.projectId) ?? 0) + 1);
    }
  }

  return (
    <div
      data-testid="projects-list-page"
      className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--paper)]"
    >
      <header
        data-mobile-topbar="true"
        className="flex h-14 shrink-0 items-center gap-1 border-b border-line bg-[var(--paper)] px-2 md:px-4"
      >
        <MobileNavButton className="ml-0" />
        <h1 className="min-w-0 flex-1 truncate px-1 text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
          {t("nav.projects")}
        </h1>
        <Button
          variant="ghost"
          size="icon"
          className="size-11 shrink-0 text-[var(--fg2)]"
          aria-label={t("nav.search")}
          asChild
        >
          <Link to="/search">
            <Search className="size-4.5" aria-hidden="true" />
          </Link>
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          data-testid="projects-list-add-btn"
          className="size-11 shrink-0 text-[var(--fg2)]"
          aria-label={t("nav.addProject")}
          onClick={() => openAddProject(true)}
        >
          <Plus className="size-5" aria-hidden="true" />
        </Button>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin pb-[calc(var(--s8u)+var(--s4u))]">
        {pinnedProjectConversations.length > 0 && (
          <section
            aria-label={t("nav.pinnedConversations")}
            data-testid="projects-pinned-conversations-section"
            className="border-b border-line"
          >
            <div className="flex h-9 items-center gap-1.5 px-4 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              <Pin className="size-3.5 shrink-0" aria-hidden="true" />
              <span>{`${t("nav.pinned")} · ${pinnedProjectConversations.length}`}</span>
            </div>
            <div>
              {pinnedProjectConversations.map((session) => (
                <PinnedProjectConversationRow
                  key={session.id}
                  session={session}
                  projectName={projectNames.get(session.projectId ?? "") ?? ""}
                />
              ))}
            </div>
          </section>
        )}

        <section aria-label={t("nav.projects")} data-testid="projects-list-section">
          <div className="flex h-9 items-center justify-between px-4 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
            <span>{`${t("nav.projects")} · ${projects.length}`}</span>
          </div>
          {projects.length === 0 ? (
            <div
              data-testid="projects-list-empty"
              className="mx-4 my-3 flex flex-col items-center gap-3 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-4 py-8 text-center"
            >
              <Folder className="size-6 text-[var(--fg3)]" aria-hidden="true" />
              <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">
                {t("nav.emptyProjects")}
              </p>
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
            <div data-testid="projects-list" className="divide-y divide-line border-y border-line">
              {projects.map((project) => {
                const count = countsByProject.get(project.id) ?? 0;
                return (
                  <Link
                    key={project.id}
                    to="/projects/$projectId"
                    params={{ projectId: project.id }}
                    data-testid={`projects-list-item-${project.id}`}
                    className="nara-focus-inset flex min-h-14 items-center gap-3 px-4 py-2.5 transition-colors hover:bg-[var(--hov)]"
                  >
                    <Folder className="size-5 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="flex min-w-0 flex-1 flex-col">
                      <span className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                        {project.name}
                      </span>
                      <span className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                        {t("project.activeCount", { count })}
                      </span>
                    </span>
                    <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                  </Link>
                );
              })}
            </div>
          )}
        </section>

        {generalSessions.length > 0 && (
          <section
            aria-label={t("nav.generalChats")}
            data-testid="projects-general-chats-section"
            className="mt-4"
          >
            <div className="flex h-9 items-center gap-1.5 px-4 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
              <MessageSquare className="size-3.5 shrink-0" aria-hidden="true" />
              <span>{`${t("nav.generalChats")} · ${generalSessions.length}`}</span>
            </div>
            <div className="divide-y divide-line border-y border-line">
              {generalSessions.map((session) => (
                <Link
                  key={session.id}
                  to="/sessions/$sessionId"
                  params={{ sessionId: session.id }}
                  data-testid={`projects-general-row-${session.id}`}
                  className="nara-focus-inset flex min-h-12 items-center gap-3 px-4 py-2 transition-colors hover:bg-[var(--hov)]"
                >
                  <StatusDot status={session.status} />
                  <span className="min-w-0 flex-1 truncate text-[length:var(--t-body)] text-[var(--fg)]">
                    {session.title?.trim() || session.purpose}
                  </span>
                  <span className="shrink-0 font-mono text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
                    {ageShort(session.updatedAt, lang)}
                  </span>
                </Link>
              ))}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
