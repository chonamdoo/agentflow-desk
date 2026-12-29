import type { Session } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import {
  BarChart2,
  ChevronDown,
  ChevronRight,
  Copy,
  FolderPlus,
  LayoutGrid,
  MessageSquare,
  Pause,
  Play,
  Plus,
  Search,
  Settings,
  Square,
  Users,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BotCharacter, type BotCharacterState } from "@/components/bots/bot-character";
import { useAnsweringBotIds } from "@/components/bots/bot-chat-progress";
import { useBotPauseConfirmation } from "@/components/bots/bot-pause-dialog";
import type { BotApiSummaryRow } from "@/components/bots/bots-api";
import { SectionLabel } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { DsContextMenu, type DsContextMenuEntry } from "@/components/ui/context-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useRateLimits } from "@/components/usage/api";
import { currentLimit, remainingLimit } from "@/components/usage/format";
import { serverOrigin, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { splitPinned } from "@/lib/project-order";
import { useSnapshot } from "@/lib/queries";
import { isActiveConversation, isSessionPinned } from "@/lib/session-filter";
import { sidebarPalette } from "@/lib/shell-metrics";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { isSessionUnread, useSessionReadStore } from "@/stores/session-read";
import { useUiStore } from "@/stores/ui";
import { useBotsStatus } from "../bots-status";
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
import { SidebarBrand, SidebarFilter, WorkspaceLinks, WorkToolLinks } from "./workspace-links";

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
      className="flex min-w-0 flex-1 items-center gap-1 rounded-[var(--r-xs)] py-0.5 pr-1 text-left text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:text-foreground focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] max-md:min-h-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)]"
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
  const setStopAllOpen = useUiStore((s) => s.setStopAllOpen);
  const attemptedPmEnsureRef = useRef<Set<string>>(new Set());
  const { projectId, sessionId } = useParams({ strict: false });
  const [filter, setFilter] = useState("");
  const [filterOpen, setFilterOpen] = useState(false);
  const [toolsOpen, setToolsOpen] = useState(false);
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

  const bindFilterEvent = useCallback((node: HTMLElement | null) => {
    if (!node) return;
    const focusInput = () => {
      requestAnimationFrame(() => {
        const input = node.querySelector<HTMLInputElement>('[data-testid="sidebar-filter-input"]');
        input?.focus();
        input?.select();
      });
    };
    const onOpen = () => {
      useUiStore.getState().setSidebarFilterPending(false);
      setFilterOpen(true);
      focusInput();
    };
    if (useUiStore.getState().sidebarFilterPending) {
      onOpen();
    }
    window.addEventListener("nara:open-sidebar-filter", onOpen);
    return () => {
      window.removeEventListener("nara:open-sidebar-filter", onOpen);
    };
  }, []);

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
  const estopActive = useBotsStatus(enableLiveBots, 15_000).data?.estop ?? false;
  const rateLimits = useRateLimits(enableLiveBots);
  const remainingPct = useMemo(() => {
    const windows = rateLimits.data?.windows ?? [];
    const now = Date.now();
    const values = windows
      .filter((w) => currentLimit(w, now))
      .map((w) => remainingLimit(w))
      .filter((v): v is number => v !== null && Number.isFinite(v));
    if (values.length === 0) {
      const entries = rateLimits.data?.summary?.entries ?? [];
      const summaryValues = entries
        .filter((e) => e.state === "available")
        .map((e) => e.limitingRemainingPercent ?? e.remainingPercent)
        .filter((v): v is number => v !== null && v !== undefined && Number.isFinite(v));
      if (summaryValues.length === 0) return null;
      return Math.max(0, Math.min(100, Math.round(Math.min(...summaryValues))));
    }
    return Math.max(0, Math.min(100, Math.round(Math.min(...values))));
  }, [rateLimits.data]);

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
  const activeConversations = allSessions.filter(isActiveConversation);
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
    const prevIds = new Set(
      pinnedSectionState.seenIds ? pinnedSectionState.seenIds.split("\n") : [],
    );
    const hasNewPinned = allPinnedConversations.some((s) => !prevIds.has(s.id));
    const nextCollapsed = hasNewPinned ? false : pinnedSectionState.collapsed;
    setPinnedSectionState({ collapsed: nextCollapsed, seenIds: pinnedConversationIdKey });
    pinnedConversationsCollapsed = nextCollapsed;
  }
  const pinnedIdSet = useMemo(
    () => new Set(pinnedConversationIdKey ? pinnedConversationIdKey.split("\n") : []),
    [pinnedConversationIdKey],
  );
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
          dedupedVisibleSessions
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
  const isDrawer = Boolean(onClose);
  const selectedSession = sessionId
    ? data?.sessions.find((session) => session.id === sessionId)
    : undefined;
  const selectedProjectId = projectId ?? selectedSession?.projectId;

  const settingsRow = (
    <NavRow
      href="/settings"
      exact={false}
      className={cn(isDrawer ? "min-h-12" : "min-h-9", "gap-3 px-2 py-1 text-[var(--fg2)]")}
      link={{
        to: "/settings",
        state: { settingsSessionId: selectedSession?.id },
      }}
    >
      <span className="grid size-5 shrink-0 place-items-center">
        <Settings className="size-4" data-testid="sidebar-settings-link" />
      </span>
      <span className="min-w-0 flex-1 truncate">{t("footer.settings")}</span>
    </NavRow>
  );

  const usageButton = (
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
        isDrawer ? "min-h-12" : "min-h-9",
        "gap-3 px-2 py-1 text-[var(--fg2)]",
      )}
    >
      <span className="grid size-5 shrink-0 place-items-center">
        <BarChart2 className="size-4" aria-hidden="true" />
      </span>
      <span className="min-w-0 flex-1 truncate text-left">{t("nav.usage")}</span>
      {remainingPct !== null && (
        <span
          data-testid="sidebar-usage-remaining"
          className="shrink-0 text-[length:var(--t-ui)] font-normal text-[var(--fg3)] tabular-nums"
        >
          {t("nav.remainingPct", { pct: remainingPct })}
        </span>
      )}
    </button>
  );

  return (
    <aside
      ref={bindFilterEvent}
      style={{ ...sidebarPalette, width }}
      data-testid="app-sidebar"
      data-drawer={isDrawer ? "true" : undefined}
      className={cn(
        "flex h-full min-h-0 shrink-0 flex-col overflow-hidden bg-[var(--bg)] text-sidebar-foreground scroll-thin",
        isDrawer
          ? "overscroll-none pt-[max(8px,env(safe-area-inset-top))] pr-3 pb-[max(12px,env(safe-area-inset-bottom))] pl-[max(12px,env(safe-area-inset-left))]"
          : "px-2 py-2 [@media(max-height:479.98px)]:overflow-y-auto",
      )}
    >
      <div data-testid="sidebar-pinned-header" className="shrink-0">
        <SidebarBrand isDrawer={isDrawer}>
          {isDrawer ? (
            <button
              type="button"
              aria-label={t("common.close")}
              data-testid="mobile-nav-close"
              onClick={onClose}
              className="grid size-11 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] outline-none transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
            >
              <X className="size-4" aria-hidden="true" />
            </button>
          ) : (
            <button
              type="button"
              aria-label={t("nav.filterProjects")}
              aria-expanded={filterOpen || filter.length > 0}
              data-testid="sidebar-filter-toggle"
              onMouseDown={(e) => {
                if (filterOpen && !filter.trim()) e.preventDefault();
              }}
              onClick={() => {
                setFilterOpen((prev) => {
                  const next = !prev;
                  if (next) {
                    requestAnimationFrame(() => {
                      const input = document.querySelector<HTMLInputElement>(
                        '[data-testid="sidebar-filter-input"]',
                      );
                      input?.focus();
                      input?.select();
                    });
                  }
                  return next;
                });
              }}
              className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] outline-none transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:size-11"
            >
              <Search className="size-4" aria-hidden="true" />
            </button>
          )}
        </SidebarBrand>
      </div>

      {!isDrawer && (
        <>
          <nav className="flex flex-col gap-0.5" data-testid="sidebar-tree-root">
            <WorkspaceLinks totalConfirmCount={totalConfirmCount} />
          </nav>

          {(filterOpen || filter.length > 0) && (
            <SidebarFilter
              filter={filter}
              setFilter={setFilter}
              onBlurEmpty={() => setFilterOpen(false)}
            />
          )}

          <StatusFilterCapsules
            value={statusFilter}
            counts={statusCounts}
            onChange={setStatusFilter}
          />
        </>
      )}

      <div
        ref={bindListScrollFade}
        className={cn(
          "flex min-h-0 flex-1 flex-col overflow-hidden",
          !isDrawer &&
            "mt-3 [@media(max-height:479.98px)]:min-h-[180px] [@media(max-height:479.98px)]:flex-none",
        )}
      >
        <ScrollArea
          data-testid="sidebar-projects"
          data-fade-up={listFades.up ? "true" : "false"}
          data-fade-down={listFades.down ? "true" : "false"}
          className={cn(
            "min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]]:scroll-pb-[calc(var(--s8u)+var(--s2u))] [&_[data-slot=scroll-area-viewport]>div]:block!",
            isDrawer &&
              "[&_[data-slot=scroll-area-viewport]]:overflow-x-hidden [&_[data-slot=scroll-area-viewport]]:overscroll-contain",
            listFades.up &&
              !listFades.down &&
              "[&_[data-slot=scroll-area-viewport]]:[mask-image:linear-gradient(transparent,black_16px,black_100%)]",
            listFades.down &&
              !listFades.up &&
              "[&_[data-slot=scroll-area-viewport]]:[mask-image:linear-gradient(black_0%,black_calc(100%-28px),transparent)]",
            listFades.up &&
              listFades.down &&
              "[&_[data-slot=scroll-area-viewport]]:[mask-image:linear-gradient(transparent,black_16px,black_calc(100%-28px),transparent)]",
          )}
        >
          <div className={cn("flex min-w-0 flex-col gap-5", isDrawer ? "pt-1 pb-4" : "pb-6")}>
            {isDrawer && (
              <div className="flex min-w-0 flex-col gap-0.5">
                <nav className="flex flex-col gap-0.5" data-testid="sidebar-tree-root">
                  <WorkspaceLinks totalConfirmCount={totalConfirmCount} />
                </nav>

                {usageButton}

                <button
                  type="button"
                  data-sidebar-row=""
                  data-testid="sidebar-tools-btn"
                  aria-expanded={toolsOpen}
                  onClick={() => setToolsOpen((prev) => !prev)}
                  className={cn(rowBase, "min-h-12 gap-3 px-2 py-1 text-[var(--fg2)]")}
                >
                  <span className="grid size-5 shrink-0 place-items-center">
                    <LayoutGrid className="size-4" aria-hidden="true" />
                  </span>
                  <span className="min-w-0 flex-1 truncate text-left">{t("nav.tools")}</span>
                  <ChevronDown
                    className={cn(
                      "size-4 shrink-0 text-[var(--fg3)] transition-transform",
                      toolsOpen && "rotate-180",
                    )}
                    aria-hidden="true"
                  />
                </button>

                {toolsOpen && (
                  <div
                    data-testid="sidebar-tools-panel"
                    className="ml-2 flex min-w-0 flex-col gap-1 border-l border-[var(--line)] pl-2"
                  >
                    <WorkToolLinks
                      onNavigate={() => {
                        setToolsOpen(false);
                        onClose?.();
                      }}
                    />
                    <SidebarHistory
                      inDrawer
                      onNavigate={() => {
                        setToolsOpen(false);
                        onClose?.();
                      }}
                    />
                    <div className="border-t border-[var(--line)] pt-1">
                      <SidebarFooter
                        desktop
                        inDrawer
                        onAction={() => setToolsOpen(false)}
                        onCloseDrawer={onClose}
                      />
                    </div>
                  </div>
                )}

                {(filterOpen || filter.length > 0) && (
                  <SidebarFilter
                    filter={filter}
                    setFilter={setFilter}
                    hideShortcut
                    onBlurEmpty={() => setFilterOpen(false)}
                  />
                )}
              </div>
            )}
            {pinnedConversationTasks.length > 0 &&
              (() => {
                const canCollapsePinned = pinnedConversationTasks.length >= 5;
                const effectivePinnedCollapsed = canCollapsePinned && pinnedConversationsCollapsed;
                return (
                  <section
                    aria-label={t("nav.pinnedConversations")}
                    data-testid="sidebar-pinned-conversations-section"
                    className="flex min-w-0 flex-col gap-0.5"
                  >
                    <div className="flex min-h-7 min-w-0 items-center gap-1 px-2">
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
                        <SectionLabel className="min-w-0 truncate font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                          {`${t("nav.pinned")} · ${pinnedConversationTasks.length}`}
                        </SectionLabel>
                      )}
                    </div>
                    {!effectivePinnedCollapsed &&
                      pinnedConversationTasks.map((task) => (
                        <ChildTaskRow key={task.id} task={task} />
                      ))}
                  </section>
                );
              })()}

            <section
              aria-label={t("nav.bots")}
              data-testid="sidebar-bots-section"
              className="flex min-w-0 flex-col"
            >
              <div className="flex min-h-7 min-w-0 items-center gap-1 px-2">
                <SectionCollapseButton
                  label={t("nav.bots")}
                  collapsed={botsCollapsed}
                  count={bots.length}
                  ariaLabel={t("nav.toggleBotsSection")}
                  testId="sidebar-bots-toggle"
                  countTestId="sidebar-bots-collapsed-count"
                  onToggle={() => setBotsCollapsed((prev) => !prev)}
                />
              </div>

              {!botsCollapsed && (
                <div className="grid grid-cols-3 gap-1 px-1 pt-2 pb-3">
                  {bots.map((bot) => {
                    const status = sidebarBotStatus(bot, rooms, waitingBotIds, answering);
                    const hasUnread = status === "needs" || status === "working";
                    const isCtxOpen = botCtxMenu?.bot.botId === bot.botId;
                    return (
                      <Link
                        key={bot.botId}
                        to="/bots/$botId"
                        params={{ botId: bot.botId }}
                        data-ctx-open={isCtxOpen ? "" : undefined}
                        onContextMenu={(event) => {
                          event.preventDefault();
                          setBotCtxMenu({ bot, x: event.clientX, y: event.clientY });
                        }}
                        className="nara-focus-inset relative flex min-w-0 flex-col items-center gap-1 rounded-[var(--r-md)] px-1 py-1.5 text-center transition-colors hover:bg-[var(--hov)]"
                      >
                        <span className="relative inline-flex size-9 items-center justify-center">
                          <BotCharacter
                            seed={bot.avatarSeed ?? `${bot.botId}:${bot.displayName}`}
                            state={BOT_CHARACTER[status]}
                            size={36}
                            ground="var(--bg)"
                            showPip={false}
                          />
                          {hasUnread && (
                            <span
                              aria-hidden="true"
                              className={cn(
                                "absolute -top-0.5 -right-0.5 size-2 rounded-full",
                                status === "needs" ? "bg-[var(--needs)]" : "bg-[var(--fg3)]",
                              )}
                            />
                          )}
                        </span>
                        <span
                          className={cn(
                            "w-full text-[length:var(--t-2xs)] leading-tight font-medium text-[var(--fg2)]",
                            isDrawer
                              ? "min-w-0 line-clamp-2 break-words [overflow-wrap:anywhere]"
                              : "truncate",
                          )}
                        >
                          {bot.displayName}
                        </span>
                      </Link>
                    );
                  })}
                  <Link
                    to="/bots"
                    search={{ create: true }}
                    aria-label={t("nav.addBot")}
                    data-testid="sidebar-add-bot-btn"
                    className="nara-focus-inset flex min-w-0 flex-col items-center gap-1 rounded-[var(--r-md)] px-1 py-1.5 text-center transition-colors hover:bg-[var(--hov)]"
                  >
                    <span className="grid size-9 place-items-center rounded-full bg-[var(--s2)] text-[var(--fg2)]">
                      <Plus className="size-4" />
                    </span>
                    <span className="w-full truncate text-[length:var(--t-2xs)] leading-tight font-medium text-[var(--fg3)]">
                      {t("nav.newBot")}
                    </span>
                  </Link>
                </div>
              )}
            </section>

            <section
              aria-label={t("nav.groupRooms")}
              data-testid="sidebar-rooms-section"
              className="flex min-w-0 flex-col gap-0.5"
            >
              <div className="flex min-h-7 min-w-0 items-center gap-1 px-2">
                <SectionCollapseButton
                  label={t("nav.groupRooms")}
                  collapsed={roomsCollapsed}
                  count={rooms.length}
                  ariaLabel={t("nav.toggleGroupRoomsSection")}
                  testId="sidebar-rooms-toggle"
                  countTestId="sidebar-rooms-collapsed-count"
                  onToggle={() => setRoomsCollapsed((prev) => !prev)}
                />
                <Button
                  variant="ghost"
                  size="icon-xs"
                  className="ml-auto shrink-0 text-muted-foreground pointer-coarse:size-11"
                  aria-label={t("nav.groupRooms")}
                  asChild
                >
                  <Link to="/bots">
                    <Plus className="size-3.5" />
                  </Link>
                </Button>
              </div>

              {!roomsCollapsed &&
                (rooms.length > 0 ? (
                  rooms.map((room) => {
                    const roomPill =
                      room.activeChainStatus === "running" ? botRowStatusPill("working", t) : null;
                    const memberBots = room.members?.length
                      ? room.members
                          .map((memberId) => bots.find((b) => b.botId === memberId))
                          .filter((b): b is BotApiSummaryRow => Boolean(b))
                          .slice(0, 3)
                      : [];
                    return (
                      <NavRow
                        key={room.roomId}
                        href={`/bots?room=${room.roomId}`}
                        link={{ to: "/bots", search: { room: room.roomId } }}
                        className="min-h-9 gap-2 px-2 py-1"
                      >
                        <span className="flex shrink-0 items-center" aria-hidden="true">
                          {memberBots.length > 0 ? (
                            memberBots.map((b, i) => (
                              <span key={b.botId} className={cn(i > 0 && "-ml-2")}>
                                <BotCharacter
                                  seed={b.avatarSeed ?? `${b.botId}:${b.displayName}`}
                                  state="IDLE"
                                  size={18}
                                  ground="var(--bg)"
                                  showPip={false}
                                />
                              </span>
                            ))
                          ) : (
                            <Users className="size-4 shrink-0 text-muted-foreground" />
                          )}
                        </span>
                        <span className="min-w-0 flex-1 truncate">{room.name}</span>
                        {roomPill && (
                          <span
                            className={cn(
                              "ml-auto shrink-0 rounded-full px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap",
                              roomPill.className,
                            )}
                          >
                            {roomPill.text}
                          </span>
                        )}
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

            {pinned.length > 0 && (
              <section aria-label={t("nav.pinnedProjects")} className="flex flex-col gap-0.5">
                <div className="flex min-h-7 items-center px-2">
                  <SectionLabel className="font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                    {t("nav.pinnedProjects")}
                  </SectionLabel>
                </div>
                <SortableProjectGroup
                  projects={pinned}
                  sessions={visibleSessions}
                  hiddenSessionIds={pinnedIdSet}
                  label={t("nav.pinnedProjects")}
                  fixedOrder={Boolean(term) || statusFilter !== "all"}
                  forceExpand={statusFilter !== "all"}
                  inDrawer={isDrawer}
                />
              </section>
            )}

            <section aria-label={t("nav.projects")} className="flex flex-col gap-0.5">
              <div className="flex min-h-7 items-center px-2">
                <SectionLabel className="font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                  <span>{t("nav.projects")}</span>
                  {others.length > 0 ? ` · ${others.length}` : ""}
                </SectionLabel>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      className="ml-auto text-muted-foreground pointer-coarse:size-11"
                      aria-label={t("nav.addProject")}
                      onClick={() => openAddProject(true)}
                    >
                      <Plus />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>{t("nav.addAProject")}</TooltipContent>
                </Tooltip>
              </div>
              {allProjects.length === 0 && !term && statusFilter === "all" && (
                <div
                  data-testid="sidebar-projects-empty"
                  className="flex flex-col items-start gap-2 rounded-[var(--r-md)] bg-[var(--hov)] px-3 py-3 text-[length:var(--t-ui)] text-[var(--fg3)]"
                >
                  <span>{t("nav.emptyProjects")}</span>
                  <Button
                    type="button"
                    size="sm"
                    data-testid="sidebar-add-first-project"
                    className="min-h-9 px-3 pointer-coarse:min-h-11"
                    onClick={() => openAddProject(true)}
                  >
                    <FolderPlus className="size-4" aria-hidden="true" />
                    <span>{t("nav.addFirstProject")}</span>
                  </Button>
                </div>
              )}
              <SortableProjectGroup
                projects={others}
                sessions={visibleSessions}
                hiddenSessionIds={pinnedIdSet}
                label={t("nav.projects")}
                fixedOrder={fixedOrder || Boolean(term) || folded || statusFilter !== "all"}
                forceExpand={statusFilter !== "all"}
                inDrawer={isDrawer}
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
            </section>

            {projectlessTasks.length > 0 &&
              (() => {
                const effectiveCollapsed = generalChatsCollapsed && !term && statusFilter === "all";
                return (
                  <section
                    aria-label={t("nav.generalChats")}
                    data-testid="sidebar-general-chats-section"
                    className="flex min-w-0 flex-col gap-0.5"
                  >
                    <div className="flex min-h-7 min-w-0 items-center gap-1 px-2">
                      <SectionCollapseButton
                        label={
                          effectiveCollapsed
                            ? t("project.tab.chat")
                            : `${t("project.tab.chat")} · ${projectlessTasks.length}`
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
            {isDrawer && <SidebarUpdateNotice />}
          </div>
        </ScrollArea>
      </div>

      {isDrawer ? (
        <div
          data-testid="sidebar-pinned-footer"
          className="mt-1 flex shrink-0 flex-col border-t border-[var(--line)] pt-2"
        >
          {settingsRow}
        </div>
      ) : (
        <>
          <SidebarUpdateNotice />

          <div
            data-testid="sidebar-pinned-footer"
            className="mt-1 flex shrink-0 flex-col gap-0.5 border-t border-[var(--line)] pt-2"
          >
            <button
              type="button"
              data-sidebar-row=""
              data-opens-stop-all=""
              data-testid="statusbar-stop-trigger"
              onClick={() => setStopAllOpen(true)}
              className={cn(
                rowBase,
                "min-h-9 gap-3 px-2 py-1",
                estopActive ? "text-[var(--failed)]" : "text-[var(--fg2)]",
              )}
            >
              <span className="grid size-5 shrink-0 place-items-center">
                <Square className="size-4" aria-hidden="true" />
              </span>
              <span className="min-w-0 flex-1 truncate text-left">
                {estopActive ? t("ambient.releaseEstop") : t("nav.stopAll")}
              </span>
            </button>

            <Popover open={toolsOpen} onOpenChange={setToolsOpen}>
              <PopoverTrigger asChild>
                <button
                  type="button"
                  data-sidebar-row=""
                  data-testid="sidebar-tools-btn"
                  className={cn(rowBase, "min-h-9 gap-3 px-2 py-1 text-[var(--fg2)]")}
                >
                  <span className="grid size-5 shrink-0 place-items-center">
                    <LayoutGrid className="size-4" aria-hidden="true" />
                  </span>
                  <span className="min-w-0 flex-1 truncate text-left">{t("nav.tools")}</span>
                </button>
              </PopoverTrigger>
              <PopoverContent
                side="right"
                align="end"
                sideOffset={8}
                className="w-60 gap-1 rounded-[var(--r-xl)] border-0 bg-[var(--s1)] p-2 shadow-[var(--lift-2)]"
              >
                <WorkToolLinks onNavigate={() => setToolsOpen(false)} />
                <div className="my-1 border-t border-[var(--line)] pt-1 flex items-center justify-between px-1">
                  <div className="flex items-center gap-1">
                    <SidebarHistory />
                    <SidebarFooter desktop />
                  </div>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setToolsOpen(false);
                      toggleSidebar();
                    }}
                  >
                    {t("nav.collapseSidebar")}
                  </Button>
                </div>
              </PopoverContent>
            </Popover>

            {usageButton}

            {settingsRow}
          </div>
        </>
      )}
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
