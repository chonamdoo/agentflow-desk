import { isSideChatSession, type Session } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import {
  ChartPie,
  ChevronDown,
  ChevronRight,
  Copy,
  FolderPlus,
  MessageSquare,
  PanelLeftClose,
  Pause,
  Pin,
  Play,
  Plus,
  Settings,
  Users,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { BotCharacter, type BotCharacterState } from "@/components/bots/bot-character";
import { useAnsweringBotIds } from "@/components/bots/bot-chat-progress";
import { useBotPauseConfirmation } from "@/components/bots/bot-pause-dialog";
import type { BotApiSummaryRow } from "@/components/bots/bots-api";
import { SectionLabel } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { DsContextMenu, type DsContextMenuEntry } from "@/components/ui/context-menu";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { serverOrigin, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { isWorkTaskSession } from "@/lib/pm-work-tasks";
import { splitPinned } from "@/lib/project-order";
import { useSnapshot } from "@/lib/queries";
import { isSessionPinned } from "@/lib/session-filter";
import { sidebarPalette } from "@/lib/shell-metrics";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { isSessionUnread, useSessionReadStore } from "@/stores/session-read";
import { useUiStore } from "@/stores/ui";
import { NavRow, rowBase } from "./nav-row";
import {
  buildPinnedConversationTasks,
  buildProjectlessSessionTasks,
  ChildTaskRow,
} from "./project-group";
import { SortableProjectGroup } from "./project-list";
import {
  LIVE_BOTS,
  SIDEBAR_BOTS_QUERY_KEY,
  sidebarBotStatus,
  useBotApprovals,
  useConfirmCount,
  usePendingToolApprovals,
  useSidebarBots,
  withToolApprovals,
} from "./sidebar-bots";
import { SidebarFooter, SidebarHistory } from "./sidebar-footer";
import { SidebarUpdateNotice } from "./sidebar-update-notice";
import { type SidebarStatusFilter, StatusFilterCapsules } from "./status-filter";
import { SubscriptionStrip } from "./subscription-strip";
import { SidebarBrand, SidebarFilter, WorkspaceLinks } from "./workspace-links";

const BOT_CHARACTER: Record<ReturnType<typeof sidebarBotStatus>, BotCharacterState> = {
  working: "WORKING",
  needs: "NEEDS_YOU",
  paused: "PAUSED",
  stopped: "ESTOPPED",
  idle: "IDLE",
};

function botRowStatusPill(
  status: ReturnType<typeof sidebarBotStatus>,
  t: ReturnType<typeof useI18n>["t"],
): { text: string; className: string } | null {
  if (status === "working") {
    return {
      text: `● ${t("nav.botStatusWorking")}`,
      className:
        "bg-[color-mix(in_oklch,var(--running,var(--status-running))_15%,transparent)] text-[var(--running,var(--status-running))]",
    };
  }
  if (status === "needs") {
    return {
      text: `⚠ ${t("nav.botStatusNeeds")}`,
      className:
        "bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_15%,transparent)] text-[var(--needs,var(--status-waiting))]",
    };
  }
  if (status === "paused" || status === "stopped") {
    return {
      text: `⏸ ${t("nav.botStatusPaused")}`,
      className:
        "bg-[color-mix(in_oklch,var(--refusal,var(--muted-foreground))_15%,transparent)] text-[var(--refusal,var(--muted-foreground))]",
    };
  }
  return null;
}

function SectionCollapseButton({
  label,
  collapsed,
  count,
  ariaLabel,
  testId,
  countTestId,
  onToggle,
}: {
  label: string;
  collapsed: boolean;
  count: number;
  ariaLabel: string;
  testId: string;
  countTestId: string;
  onToggle: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={!collapsed}
      aria-label={ariaLabel}
      data-testid={testId}
      className="flex min-w-0 flex-1 items-center gap-1 rounded-[var(--r-xs)] py-0.5 pr-1 text-left text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:text-foreground focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
    >
      {collapsed ? (
        <ChevronRight className="size-3 shrink-0" />
      ) : (
        <ChevronDown className="size-3 shrink-0" />
      )}
      <SectionLabel className="min-w-0 truncate">{label}</SectionLabel>
      {collapsed && (
        <span
          data-testid={countTestId}
          className="shrink-0 rounded-full bg-[var(--s2,var(--sidebar-accent))] px-1.5 py-0.5 font-mono text-3xs leading-none text-muted-foreground tabular-nums"
        >
          {count}
        </span>
      )}
    </button>
  );
}

export function Sidebar({
  width,
  onClose,
  enableLiveBots = LIVE_BOTS,
}: {
  width: number | string;
  onClose?: () => void;
  enableLiveBots?: boolean;
}) {
  const { data } = useSnapshot();
  const client = useClient();
  const { t } = useI18n();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar);
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);
  const setUsageOverlayOpen = useUiStore((s) => s.setUsageOverlayOpen);
  const attemptedPmEnsureRef = useRef<Set<string>>(new Set());
  const { projectId, sessionId } = useParams({ strict: false });
  const [filter, setFilter] = useState("");
  const [statusFilter, setStatusFilter] = useState<SidebarStatusFilter>("all");
  const [showProjects, setShowProjects] = useState(false);
  const [generalChatsCollapsed, setGeneralChatsCollapsed] = useState(false);
  const [pinnedSectionState, setPinnedSectionState] = useState<{
    collapsed: boolean;
    seenIds: string;
  }>({ collapsed: false, seenIds: "" });
  const [botsCollapsed, setBotsCollapsed] = useState(false);
  const [roomsCollapsed, setRoomsCollapsed] = useState(false);
  const [listFades, setListFades] = useState({ up: false, down: false });
  const baselineMs = useSessionReadStore((s) => s.baselineMs);
  const seenUpdatedAt = useSessionReadStore((s) => s.seenUpdatedAt);
  const toolApprovals = usePendingToolApprovals().data ?? [];
  const [botCtxMenu, setBotCtxMenu] = useState<{
    bot: BotApiSummaryRow;
    x: number;
    y: number;
  } | null>(null);

  const bindListScrollFade = useCallback((root: HTMLDivElement | null) => {
    if (!root) return;
    const viewport = root.querySelector<HTMLElement>("[data-slot=scroll-area-viewport]");
    if (!viewport) return;
    const measure = () => {
      const up = viewport.scrollTop > 1;
      const down = viewport.scrollTop + viewport.clientHeight < viewport.scrollHeight - 1;
      setListFades((prev) => (prev.up === up && prev.down === down ? prev : { up, down }));
    };
    measure();
    viewport.addEventListener("scroll", measure, { passive: true });
    const observer =
      typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => measure()) : null;
    observer?.observe(viewport);
    const content = viewport.firstElementChild;
    if (content) observer?.observe(content);
    return () => {
      viewport.removeEventListener("scroll", measure);
      observer?.disconnect();
    };
  }, []);

  useEffect(() => {
    if (data?.runner.state !== "connected") return;
    const ensurePm = client.orchestration?.ensure;
    if (!ensurePm) return;
    const pms = data.roleSessions?.pms ?? {};
    const livePmProjects = new Set(
      data.sessions
        .filter((s) => s.role === "pm" && !s.archivedAt && s.projectId)
        .map((s) => s.projectId as string),
    );
    for (const project of data.projects) {
      if (project.archivedAt) continue;
      if (pms[project.id] || livePmProjects.has(project.id)) {
        attemptedPmEnsureRef.current.add(project.id);
        continue;
      }
      if (attemptedPmEnsureRef.current.has(project.id)) continue;
      attemptedPmEnsureRef.current.add(project.id);
      void ensurePm("pm", project.id).catch((error: unknown) => {
        console.warn("Failed to ensure PM for project", project.id, error);
      });
    }
  }, [client, data]);

  const patchSidebarBot = async (botId: string, body: Record<string, unknown>) => {
    try {
      await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}`, {
        method: "PATCH",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
    } catch {
      return;
    }
  };

  const botsQuery = useSidebarBots(enableLiveBots);
  const totalConfirmCount = useConfirmCount(enableLiveBots);

  const fixedOrder = Boolean(data?.af?.projects.length);
  const term = filter.trim().toLowerCase();
  const allProjects = data?.projects ?? [];
  const allSessions = data?.sessions ?? [];
  const readState = { baselineMs, seenUpdatedAt };
  const waitingSessionIds = new Set<string>();
  for (const item of withToolApprovals(data?.inbox ?? [], toolApprovals, allSessions)) {
    if (item.sessionId && item.status === "open") {
      waitingSessionIds.add(item.sessionId);
    }
  }
  const activeConversations = allSessions.filter(
    (s) =>
      (s.role === "agent" || s.role === "pm") &&
      !s.archivedAt &&
      !isSideChatSession(s) &&
      !isWorkTaskSession(s),
  );
  const matchesStatus = (s: Session, mode: SidebarStatusFilter): boolean => {
    if (mode === "all") return true;
    if (mode === "running") return s.status === "running" || s.status === "starting";
    if (mode === "waiting") {
      return s.status === "waiting" || waitingSessionIds.has(s.id);
    }
    return isSessionUnread(s, sessionId, readState);
  };
  const statusCounts = {
    all: activeConversations.length,
    running: activeConversations.filter((s) => matchesStatus(s, "running")).length,
    waiting: activeConversations.filter((s) => matchesStatus(s, "waiting")).length,
    unread: activeConversations.filter((s) => matchesStatus(s, "unread")).length,
  };
  const projectNames = new Map(allProjects.map((project) => [project.id, project.name]));
  const allPinnedConversations = activeConversations.filter(isSessionPinned);
  const pinnedConversationIdKey = allPinnedConversations
    .map((s) => s.id)
    .sort()
    .join("\n");
  let pinnedConversationsCollapsed = pinnedSectionState.collapsed;
  if (pinnedSectionState.seenIds !== pinnedConversationIdKey) {
    const prevIds = new Set(pinnedSectionState.seenIds ? pinnedSectionState.seenIds.split("\n") : []);
    const hasNewPinned = allPinnedConversations.some((s) => !prevIds.has(s.id));
    const nextCollapsed = hasNewPinned ? false : pinnedSectionState.collapsed;
    setPinnedSectionState({ collapsed: nextCollapsed, seenIds: pinnedConversationIdKey });
    pinnedConversationsCollapsed = nextCollapsed;
  }
  const pinnedIdSet = new Set(allPinnedConversations.map((s) => s.id));
  const pinnedByStatus = allPinnedConversations.filter((s) => matchesStatus(s, statusFilter));
  const pinnedByTerm = term
    ? pinnedByStatus.filter((s) => {
        const titleMatch = (s.title?.trim() || s.purpose).toLowerCase().includes(term);
        const projectMatch = s.projectId
          ? (projectNames.get(s.projectId) ?? "").toLowerCase().includes(term)
          : false;
        return titleMatch || projectMatch;
      })
    : pinnedByStatus;
  const pinnedConversationTasks = buildPinnedConversationTasks(pinnedByTerm, projectNames);
  const visibleSessions =
    statusFilter === "all"
      ? allSessions
      : activeConversations.filter((s) => matchesStatus(s, statusFilter));
  const dedupedVisibleSessions = visibleSessions.filter((s) => !pinnedIdSet.has(s.id));
  const isProjectlessSession = (s: Session) => !s.projectId || s.projectId.trim().length === 0;
  const projectlessByStatus = activeConversations.filter(
    (s) => isProjectlessSession(s) && !pinnedIdSet.has(s.id) && matchesStatus(s, statusFilter),
  );
  const projectlessSessions = term
    ? projectlessByStatus.filter((s) => (s.title?.trim() || s.purpose).toLowerCase().includes(term))
    : projectlessByStatus;
  const projectlessTasks = buildProjectlessSessionTasks(projectlessSessions);
  const projectsWithMatches =
    statusFilter === "all"
      ? null
      : new Set(
          visibleSessions
            .map((s) => s.projectId)
            .filter((id): id is string => typeof id === "string" && id.trim().length > 0),
        );
  const projectsByTerm = term
    ? allProjects.filter((project) => project.name.toLowerCase().includes(term))
    : allProjects;
  const projects = projectsWithMatches
    ? projectsByTerm.filter((project) => projectsWithMatches.has(project.id))
    : projectsByTerm;
  const { pinned, others } = fixedOrder ? { pinned: [], others: projects } : splitPinned(projects);
  const bots = botsQuery.data?.bots ?? [];
  const { requestPause, pauseDialog } = useBotPauseConfirmation(
    (id) => bots.find((bot) => bot.botId === id && bot.state !== "paused")?.displayName,
    (id) => void patchSidebarBot(id, { state: "paused" }),
  );
  const rooms = botsQuery.data?.rooms ?? [];
  const waitingBotIds = (useBotApprovals(enableLiveBots).data ?? []).map((card) => card.botId);
  const answering = useAnsweringBotIds();
  const compact = others.length > 5 && !term;
  const folded = compact && !showProjects;
  const selectedSession = sessionId
    ? data?.sessions.find((session) => session.id === sessionId)
    : undefined;
  const selectedProjectId = projectId ?? selectedSession?.projectId;

  return (
    <aside
      style={{ ...sidebarPalette, width }}
      data-testid="app-sidebar"
      className="flex h-full shrink-0 flex-col overflow-hidden bg-[var(--shell-sidebar-light)] text-sidebar-foreground dark:bg-[var(--shell-sidebar-dark)]"
    >
      <SidebarBrand>
        {onClose ? (
          <Button
            variant="ghost"
            size="icon-sm"
            className="ml-auto size-[var(--sz-control-lg)] shrink-0 text-muted-foreground"
            onClick={onClose}
            aria-label={t("nav.closeMenu")}
          >
            <X />
          </Button>
        ) : (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="ml-auto shrink-0 text-muted-foreground"
                onClick={toggleSidebar}
                aria-label={t("nav.collapseSidebar")}
              >
                <PanelLeftClose />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("nav.collapseSidebarTip", { shortcut: formatCombo(shortcut("sidebar").combo) })}
            </TooltipContent>
          </Tooltip>
        )}
      </SidebarBrand>

      <SidebarFilter filter={filter} setFilter={setFilter} hideShortcut={Boolean(onClose)} />
      <StatusFilterCapsules
        value={statusFilter}
        counts={statusCounts}
        singleRow={Boolean(onClose)}
        onChange={setStatusFilter}
      />
      <nav
        className="flex flex-col px-[var(--s3u)] pt-[var(--s2_5u)]"
        data-testid="sidebar-tree-root"
      >
        <WorkspaceLinks totalConfirmCount={totalConfirmCount} />
        <NavRow href="/bots" link={{ to: "/bots" }}>
          <Users className="size-4 shrink-0" />
          <span className="min-w-0 flex-1 truncate">{t("nav.botsAndRooms")}</span>
        </NavRow>
      </nav>

      <div ref={bindListScrollFade} className="mt-2 flex min-h-0 flex-1 flex-col">
        <ScrollArea
          data-testid="sidebar-projects"
          data-fade-up={listFades.up ? "true" : "false"}
          data-fade-down={listFades.down ? "true" : "false"}
          className={cn(
            "min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]]:scroll-pb-[calc(var(--s8u)+var(--s2u))] [&_[data-slot=scroll-area-viewport]>div]:block!",
            listFades.up &&
              "[&_[data-slot=scroll-area-viewport]]:[mask-image:linear-gradient(transparent,black_24px,black_100%)]",
            listFades.down &&
              !listFades.up &&
              "[&_[data-slot=scroll-area-viewport]]:[mask-image:linear-gradient(black_0%,black_calc(100%-40px),transparent)]",
            listFades.up &&
              listFades.down &&
              "[&_[data-slot=scroll-area-viewport]]:[mask-image:linear-gradient(transparent,black_24px,black_calc(100%-40px),transparent)]",
          )}
        >
          <div className="flex min-w-0 flex-col gap-3 px-[var(--s3u)] pb-[calc(var(--s7u)+var(--s2u))]">
            {pinnedConversationTasks.length > 0 &&
              (() => {
                const canCollapsePinned = pinnedConversationTasks.length >= 5;
                const effectivePinnedCollapsed =
                  canCollapsePinned &&
                  pinnedConversationsCollapsed &&
                  !term &&
                  statusFilter === "all";
                return (
                  <section
                    aria-label={t("nav.pinnedConversations")}
                    data-testid="sidebar-pinned-conversations-section"
                    className="flex min-w-0 flex-col gap-0.5"
                  >
                    <div className="flex h-7 min-w-0 items-center gap-1 pl-2">
                      {canCollapsePinned ? (
                        <SectionCollapseButton
                          label={
                            effectivePinnedCollapsed
                              ? t("nav.pinned")
                              : `${t("nav.pinned")} · ${pinnedConversationTasks.length}`
                          }
                          collapsed={effectivePinnedCollapsed}
                          count={pinnedConversationTasks.length}
                          ariaLabel={t("nav.pinnedConversations")}
                          testId="sidebar-pinned-conversations-toggle"
                          countTestId="sidebar-pinned-conversations-collapsed-count"
                          onToggle={() =>
                            setPinnedSectionState((prev) => ({
                              ...prev,
                              collapsed: !prev.collapsed,
                            }))
                          }
                        />
                      ) : (
                        <>
                          <Pin className="size-3 shrink-0 text-muted-foreground/70" />
                          <SectionLabel className="min-w-0 truncate">
                            {`${t("nav.pinned")} · ${pinnedConversationTasks.length}`}
                          </SectionLabel>
                        </>
                      )}
                    </div>
                    {!effectivePinnedCollapsed &&
                      pinnedConversationTasks.map((task) => (
                        <ChildTaskRow key={task.id} task={task} />
                      ))}
                  </section>
                );
              })()}

            {pinned.length > 0 && (
              <section aria-label={t("nav.pinnedProjects")} className="flex flex-col gap-0.5">
                <div className="flex h-7 items-center gap-1.5 pt-1 pl-2">
                  <Pin className="size-3 text-muted-foreground/70" />
                  <SectionLabel>{t("nav.pinnedProjects")}</SectionLabel>
                </div>
                <SortableProjectGroup
                  projects={pinned}
                  sessions={dedupedVisibleSessions}
                  label={t("nav.pinnedProjects")}
                  fixedOrder={Boolean(term) || statusFilter !== "all"}
                  forceExpand={statusFilter !== "all"}
                />
              </section>
            )}

            {projectlessTasks.length > 0 && (() => {
              const effectiveCollapsed =
                generalChatsCollapsed && !term && statusFilter === "all";
              return (
                <section
                  aria-label={t("nav.generalChats")}
                  data-testid="sidebar-general-chats-section"
                  className="flex min-w-0 flex-col gap-0.5"
                >
                  <div className="flex h-7 min-w-0 items-center gap-1 pl-2">
                    <SectionCollapseButton
                      label={
                        effectiveCollapsed
                          ? t("nav.generalChats")
                          : `${t("nav.generalChats")} · ${projectlessTasks.length}`
                      }
                      collapsed={effectiveCollapsed}
                      count={projectlessTasks.length}
                      ariaLabel={t("nav.generalChats")}
                      testId="sidebar-general-chats-toggle"
                      countTestId="sidebar-general-chats-collapsed-count"
                      onToggle={() => setGeneralChatsCollapsed((prev) => !prev)}
                    />
                  </div>
                  {!effectiveCollapsed &&
                    projectlessTasks.map((task) => <ChildTaskRow key={task.id} task={task} />)}
                </section>
              );
            })()}

            <section aria-label={t("nav.projects")} className="flex flex-col gap-0.5">
              <div className="flex min-h-[var(--sz-control-sm)] items-center pr-[var(--s1u)] pl-[var(--s2u)]">
                <SectionLabel>
                  <span>{t("nav.projects")}</span> · {others.length}
                </SectionLabel>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      className="ml-auto text-muted-foreground"
                      aria-label={t("nav.addProject")}
                      onClick={() => openAddProject(true)}
                    >
                      <Plus />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>{t("nav.addAProject")}</TooltipContent>
                </Tooltip>
              </div>
              <SortableProjectGroup
                projects={others}
                sessions={dedupedVisibleSessions}
                label={t("nav.projects")}
                fixedOrder={fixedOrder || Boolean(term) || folded || statusFilter !== "all"}
                forceExpand={statusFilter !== "all"}
                visible={
                  folded
                    ? (project, index) => index < 4 || project.id === selectedProjectId
                    : undefined
                }
              />
              {statusFilter !== "all" &&
                pinnedConversationTasks.length === 0 &&
                pinned.length === 0 &&
                others.length === 0 &&
                projectlessTasks.length === 0 && (
                <div
                  data-testid="sidebar-filter-empty"
                  className="flex flex-col items-start gap-2 rounded-[var(--r-md)] bg-[var(--hov)] px-3 py-3 text-[length:var(--t-ui)] text-[var(--fg3)]"
                >
                  <span>{t("nav.filterEmpty")}</span>
                  <button
                    type="button"
                    data-testid="sidebar-filter-reset"
                    onClick={() => setStatusFilter("all")}
                    className="nara-focus-inset min-h-8 rounded-[var(--r-pill)] bg-[var(--sel)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] hover:bg-[var(--s3)] max-md:min-h-[var(--sz-control-lg)]"
                  >
                    {t("nav.filterReset")}
                  </button>
                </div>
              )}
              {compact && (
                <button
                  type="button"
                  data-sidebar-row=""
                  className={cn(rowBase, "text-[length:var(--t-ui)]")}
                  aria-expanded={showProjects}
                  onClick={() => setShowProjects((open) => !open)}
                >
                  <ChevronDown className={cn("size-4", showProjects && "rotate-180")} />
                  {showProjects
                    ? t("nav.foldProjects")
                    : t("nav.showProjects", { count: others.length })}
                </button>
              )}
              {data && data.projects.length === 0 && (
                <button
                  type="button"
                  data-sidebar-row=""
                  onClick={() => openAddProject(true)}
                  className={rowBase}
                >
                  <FolderPlus className="size-4" /> {t("nav.addFirstProject")}
                </button>
              )}
            </section>

            <section
              aria-label={t("nav.bots")}
              data-testid="sidebar-bots-section"
              className="flex min-w-0 flex-col gap-0.5"
            >
              <div className="flex h-7 min-w-0 items-center gap-1 pl-2">
                <SectionCollapseButton
                  label={t("nav.bots")}
                  collapsed={botsCollapsed}
                  count={bots.length}
                  ariaLabel={t("nav.toggleBotsSection")}
                  testId="sidebar-bots-toggle"
                  countTestId="sidebar-bots-collapsed-count"
                  onToggle={() => setBotsCollapsed((prev) => !prev)}
                />
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      className="ml-auto shrink-0 text-muted-foreground"
                      aria-label={t("nav.addBot")}
                      data-testid="sidebar-add-bot-btn"
                      asChild
                    >
                      <Link to="/bots" search={{ create: true }}>
                        <Plus />
                      </Link>
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>{t("nav.addBot")}</TooltipContent>
                </Tooltip>
              </div>

              {!botsCollapsed &&
                (bots.length > 0 ? (
                  bots.map((bot) => {
                    const status = sidebarBotStatus(bot, rooms, waitingBotIds, answering);
                    const pill = botRowStatusPill(status, t);
                    const isCtxOpen = botCtxMenu?.bot.botId === bot.botId;
                    return (
                      <NavRow
                        key={bot.botId}
                        href={`/bots/${bot.botId}`}
                        link={{ to: "/bots/$botId", params: { botId: bot.botId } }}
                        ctxOpen={isCtxOpen}
                        onContextMenu={(event) => {
                          event.preventDefault();
                          setBotCtxMenu({ bot, x: event.clientX, y: event.clientY });
                        }}
                      >
                        <BotCharacter
                          seed={bot.avatarSeed ?? `${bot.botId}:${bot.displayName}`}
                          state={BOT_CHARACTER[status]}
                          size={18}
                          ground="var(--sunk, var(--sidebar))"
                        />
                        <span className="min-w-0 flex-1 truncate font-medium">
                          {bot.displayName}
                        </span>
                        {pill && (
                          <span
                            className={cn(
                              "ml-auto shrink-0 rounded-full px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap",
                              pill.className,
                            )}
                          >
                            {pill.text}
                          </span>
                        )}
                      </NavRow>
                    );
                  })
                ) : (
                  <NavRow href="/bots" link={{ to: "/bots" }}>
                    <BotCharacter
                      seed="agentflow-bots"
                      state="WORKING"
                      size={18}
                      ground="var(--sunk, var(--sidebar))"
                      showPip={false}
                      decorative
                      testId="sidebar-bots"
                    />
                    <span className="min-w-0 flex-1 truncate font-medium">{t("nav.bots")}</span>
                  </NavRow>
                ))}
            </section>

            <section
              aria-label={t("nav.groupRooms")}
              data-testid="sidebar-rooms-section"
              className="flex min-w-0 flex-col gap-0.5"
            >
              <div className="flex h-7 min-w-0 items-center gap-1 pl-2">
                <SectionCollapseButton
                  label={t("nav.groupRooms")}
                  collapsed={roomsCollapsed}
                  count={rooms.length}
                  ariaLabel={t("nav.toggleGroupRoomsSection")}
                  testId="sidebar-rooms-toggle"
                  countTestId="sidebar-rooms-collapsed-count"
                  onToggle={() => setRoomsCollapsed((prev) => !prev)}
                />
              </div>

              {!roomsCollapsed &&
                (rooms.length > 0 ? (
                  rooms.map((room) => {
                    const roomPill =
                      room.activeChainStatus === "running" ? botRowStatusPill("working", t) : null;
                    return (
                      <NavRow
                        key={room.roomId}
                        href={`/bots?room=${room.roomId}`}
                        link={{ to: "/bots", search: { room: room.roomId } }}
                      >
                        <Users className="size-3.5 shrink-0 text-muted-foreground" />
                        <span className="min-w-0 flex-1 truncate">{room.name}</span>
                        {roomPill ? (
                          <span
                            className={cn(
                              "ml-auto shrink-0 rounded-full px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap",
                              roomPill.className,
                            )}
                          >
                            {roomPill.text}
                          </span>
                        ) : room.memberCount > 0 ? (
                          <span className="ml-auto shrink-0 font-mono text-3xs text-muted-foreground tabular-nums">
                            {room.memberCount}
                          </span>
                        ) : null}
                      </NavRow>
                    );
                  })
                ) : (
                  <div
                    data-testid="sidebar-rooms-empty"
                    className="min-w-0 px-2 py-1 text-xs leading-snug break-words text-muted-foreground"
                  >
                    {t("nav.emptyGroupRooms")}
                  </div>
                ))}
            </section>
          </div>
        </ScrollArea>
      </div>

      <SidebarUpdateNotice />

      <div className="flex shrink-0 flex-col gap-[var(--s0_5u)] px-[var(--s3u)] pt-[var(--s2u)] has-[+fieldset]:pt-[var(--s1u)]">
        <button
          type="button"
          data-sidebar-row=""
          data-testid="sidebar-usage-btn"
          onClick={() => {
            onClose?.();
            setUsageOverlayOpen(true);
          }}
          className={cn(
            rowBase,
            "gap-[calc(var(--s3u)-var(--shell-stroke))] text-fg2 hover:bg-[var(--hov)] hover:text-fg",
          )}
        >
          <ChartPie
            className="size-[calc(var(--sz-icon-lg)-var(--shell-stroke))] shrink-0"
            aria-hidden="true"
          />
          <span className="min-w-0 flex-1 truncate text-left">{t("nav.usage")}</span>
        </button>
      </div>
      <div className="flex shrink-0 items-center gap-[var(--s1u)] px-[var(--s3u)] pt-[var(--s0_5u)] pb-[var(--s2u)] has-[+fieldset]:pb-[var(--s0_5u)]">
        <NavRow
          href="/settings"
          className="flex-1 gap-[calc(var(--s3u)-var(--shell-stroke))] text-fg2"
          exact={false}
          link={{
            to: "/settings/$section",
            params: { section: "general" },
            state: { settingsSessionId: selectedSession?.id },
          }}
        >
          <Settings
            className="size-[calc(var(--sz-icon-lg)-var(--shell-stroke))] shrink-0"
            data-testid="sidebar-settings-link"
          />
          <span className="min-w-0 flex-1 truncate">{t("footer.settings")}</span>
        </NavRow>
        {!onClose && (
          <>
            <SidebarHistory />
            <SidebarFooter desktop />
          </>
        )}
      </div>
      {onClose && <SidebarFooter />}
      <SubscriptionStrip activeId={selectedSession?.accountId} />
      {pauseDialog}
      {botCtxMenu && (
        <DsContextMenu
          open
          x={botCtxMenu.x}
          y={botCtxMenu.y}
          header={{ title: botCtxMenu.bot.displayName, subtitle: botCtxMenu.bot.botId }}
          entries={((): DsContextMenuEntry[] => {
            const target = botCtxMenu.bot;
            const isPaused = target.state === "paused";
            const level = target.autonomyLevel ?? 0;
            return [
              {
                kind: "item",
                id: "open-chat",
                label: "대화 열기",
                icon: <MessageSquare className="size-3.5" />,
                onSelect: () => {
                  void navigate({ to: "/bots/$botId", params: { botId: target.botId } });
                },
              },
              { kind: "separator" },
              { kind: "group", label: "확인 기준" },
              {
                kind: "item",
                id: "tier-0",
                label: "매번 확인",
                checked: level === 0,
                onSelect: () => {
                  void patchSidebarBot(target.botId, { autonomyLevel: 0 });
                },
              },
              {
                kind: "item",
                id: "tier-1",
                label: "위험할 때만 확인",
                checked: level === 1,
                onSelect: () => {
                  void patchSidebarBot(target.botId, { autonomyLevel: 1 });
                },
              },
              {
                kind: "item",
                id: "tier-2",
                label: "바로 실행",
                checked: level >= 2,
                onSelect: () => {
                  void patchSidebarBot(target.botId, { autonomyLevel: 2 });
                },
              },
              { kind: "separator" },
              {
                kind: "item",
                id: "toggle-pause",
                label: isPaused ? "다시 켜기" : "이 봇 멈추기",
                icon: isPaused ? <Play className="size-3.5" /> : <Pause className="size-3.5" />,
                onSelect: () => {
                  if (isPaused) void patchSidebarBot(target.botId, { state: "active" });
                  else requestPause(target.botId);
                },
              },
              {
                kind: "item",
                id: "copy-id",
                label: "봇 ID 복사",
                icon: <Copy className="size-3.5" />,
                onSelect: () => {
                  void navigator.clipboard?.writeText(target.botId);
                },
              },
            ];
          })()}
          onClose={() => setBotCtxMenu(null)}
        />
      )}
    </aside>
  );
}
