import type { Session } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import {
  AlertTriangle,
  BarChart2,
  ChevronDown,
  ChevronRight,
  Ellipsis,
  LayoutGrid,
  ListFilter,
  PanelLeft,
  Plus,
  Settings,
  Users,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { BotCharacter, type BotCharacterState } from "@/components/bots/bot-character";
import { useAnsweringBotIds } from "@/components/bots/bot-chat-progress";
import { buildBotContextMenuEntries } from "@/components/bots/bot-menu-entries";
import { useBotStateConfirmations } from "@/components/bots/bot-pause-dialog";
import { type BotApiSummaryRow, deleteBot, patchBot } from "@/components/bots/bots-api";
import { SectionLabel } from "@/components/common/bits";
import { computeSidebarUsageAlert } from "@/components/nara/usage-overlay-model";
import { useBotsStatus } from "@/components/shell/bots-status";
import { Button } from "@/components/ui/button";
import { DsContextMenu } from "@/components/ui/context-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useRateLimits } from "@/components/usage/api";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { splitPinned } from "@/lib/project-order";
import { useSnapshot } from "@/lib/queries";
import { isActiveConversation, isSessionPinned } from "@/lib/session-filter";
import { sidebarPalette } from "@/lib/shell-metrics";
import { formatComboParts, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useTurnBookmarksStore } from "@/stores/turn-bookmarks";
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
  useSidebarBots,
} from "./sidebar-bots";
import { SidebarFooter, SidebarHistory } from "./sidebar-footer";
import { SidebarUpdateNotice } from "./sidebar-update-notice";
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
      text: status === "stopped" ? t("nav.botStatusStopped") : `⏸ ${t("nav.botStatusPaused")}`,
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
  const { t, lang } = useI18n();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar);
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);
  const setUsageOverlayOpen = useUiStore((s) => s.setUsageOverlayOpen);
  const attemptedPmEnsureRef = useRef<Set<string>>(new Set());
  const {
    projectId,
    sessionId,
    botId: routeBotId,
  } = useParams({ strict: false }) as {
    projectId?: string;
    sessionId?: string;
    botId?: string;
  };
  const [filter, setFilter] = useState("");
  const [filterOpen, setFilterOpen] = useState(false);
  const filterFocusRef = useRef(false);
  const bindFilterInput = useCallback((input: HTMLInputElement | null) => {
    if (!input || !filterFocusRef.current) return;
    filterFocusRef.current = false;
    input.focus();
    input.select();
  }, []);
  const [toolsOpen, setToolsOpen] = useState(false);
  const [showProjects, setShowProjects] = useState(false);
  const [generalChatsCollapsed, setGeneralChatsCollapsed] = useState(false);
  const [pinnedSectionState, setPinnedSectionState] = useState<{
    collapsed: boolean;
    seenIds: string;
  }>({ collapsed: false, seenIds: "" });
  const [botsCollapsed, setBotsCollapsed] = useState(false);
  const [roomsCollapsed, setRoomsCollapsed] = useState(false);
  const [listFades, setListFades] = useState({ up: false, down: false });
  const [botCtxMenu, setBotCtxMenu] = useState<{
    botId: string;
    x: number;
    y: number;
  } | null>(null);
  const lastBotMenuTriggerRef = useRef<HTMLElement | null>(null);

  const bindFilterEvent = useCallback((node: HTMLElement | null) => {
    if (!node) return;
    const onOpen = () => {
      useUiStore.getState().setSidebarFilterPending(false);
      const existing = node.querySelector<HTMLInputElement>('[data-testid="sidebar-filter-input"]');
      if (existing) {
        filterFocusRef.current = false;
        existing.focus();
        existing.select();
        return;
      }
      filterFocusRef.current = true;
      setFilterOpen(true);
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

  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();

  const patchSidebarBot = async (botId: string, body: Parameters<typeof patchBot>[1]) => {
    const result = await patchBot(botId, body);
    if (!result.ok) {
      toast.error(result.error || t("botMenu.updateFailed"));
      return;
    }
    await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
  };

  const archiveSidebarBot = async (botId: string) => {
    const result = await deleteBot(botId);
    if (!result.ok) {
      toast.error(result.error || t("botMenu.updateFailed"));
      return;
    }
    useTurnBookmarksStore.getState().deleteBot(botId);
    await queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
    if (routeBotId === botId) {
      void navigate({ to: "/bots", replace: true });
    }
  };

  const botsQuery = useSidebarBots(enableLiveBots);
  const estopActive = useBotsStatus(enableLiveBots, 15_000).data?.estop === true;
  const totalConfirmCount = useConfirmCount(enableLiveBots);
  const rateLimits = useRateLimits(enableLiveBots);
  const usageAlert = useMemo(
    () => computeSidebarUsageAlert(rateLimits.data, Date.now()),
    [rateLimits.data],
  );
  const sidebarBotsForMenu = botsQuery.data?.bots ?? [];
  const { requestPause, requestArchive, confirmDialog } = useBotStateConfirmations(
    (id) => sidebarBotsForMenu.find((item) => item.botId === id)?.displayName,
    {
      pause: (id) => {
        void patchSidebarBot(id, { state: "paused" });
      },
      archive: (id) => {
        void archiveSidebarBot(id);
      },
    },
    { returnFocusTo: lastBotMenuTriggerRef },
  );

  const fixedOrder = Boolean(data?.af?.projects.length);
  const term = filter.trim().toLowerCase();
  const allProjects = data?.projects ?? [];
  const allSessions = data?.sessions ?? [];
  const activeConversations = allSessions.filter(isActiveConversation);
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
  const pinnedByTerm = term
    ? allPinnedConversations.filter((s) => {
        const titleMatch = (s.title?.trim() || s.purpose).toLowerCase().includes(term);
        const projectMatch = s.projectId
          ? (projectNames.get(s.projectId) ?? "").toLowerCase().includes(term)
          : false;
        return titleMatch || projectMatch;
      })
    : allPinnedConversations;
  const pinnedConversationTasks = buildPinnedConversationTasks(pinnedByTerm, projectNames);
  const visibleSessions = allSessions;
  const isProjectlessSession = (s: Session) => !s.projectId || s.projectId.trim().length === 0;
  const projectlessActive = activeConversations.filter(
    (s) => isProjectlessSession(s) && !pinnedIdSet.has(s.id),
  );
  const projectlessSessions = term
    ? projectlessActive.filter((s) => (s.title?.trim() || s.purpose).toLowerCase().includes(term))
    : projectlessActive;
  const projectlessTasks = buildProjectlessSessionTasks(projectlessSessions);
  const projects = term
    ? allProjects.filter((project) => project.name.toLowerCase().includes(term))
    : allProjects;
  const { pinned, others } = fixedOrder ? { pinned: [], others: projects } : splitPinned(projects);
  const bots = botsQuery.data?.bots ?? [];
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
      <SidebarUpdateNotice />
      <span
        aria-hidden="true"
        className="ml-auto shrink-0 font-mono text-[length:var(--t-2xs)] tracking-wider text-[var(--fg4)] max-md:hidden pointer-coarse:hidden"
      >
        {formatComboParts(shortcut("settings").combo).join(" ")}
      </span>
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
      {usageAlert && (
        <span
          data-testid="sidebar-usage-warning"
          data-state={usageAlert.kind}
          className={cn(
            "inline-flex shrink-0 items-center gap-1 text-[length:var(--t-2xs)] font-medium tabular-nums",
            usageAlert.kind === "exhausted" ? "text-[var(--failed)]" : "text-[var(--amb)]",
          )}
        >
          <AlertTriangle className="size-3.5" aria-hidden="true" />
          <span>
            {usageAlert.kind === "exhausted"
              ? lang === "ko"
                ? "소진"
                : "Limit"
              : lang === "ko"
                ? "임박"
                : "Low"}
          </span>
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
          : "border-r border-[var(--line)] px-2 py-2 [@media(max-height:479.98px)]:overflow-y-auto",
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
              aria-label={t("nav.collapseSidebar")}
              data-testid="sidebar-collapse-btn"
              onClick={toggleSidebar}
              className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] outline-none transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:size-11"
            >
              <PanelLeft className="size-4" aria-hidden="true" />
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
              inputRef={bindFilterInput}
              onBlurEmpty={() => {
                setFilterOpen(false);
                if (filter) setFilter("");
              }}
            />
          )}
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
                    inputRef={bindFilterInput}
                    onBlurEmpty={() => {
                      setFilterOpen(false);
                      if (filter) setFilter("");
                    }}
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
                <Link
                  to="/bots"
                  search={{ create: true }}
                  aria-label={t("nav.addBot")}
                  data-testid="sidebar-add-bot-btn"
                  className="nara-focus-inset ml-auto inline-flex min-h-7 shrink-0 items-center gap-1 rounded-[var(--r-sm)] px-[var(--s1_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:min-h-11"
                >
                  <Plus className="size-3.5" aria-hidden="true" />
                  <span>{t("nav.newBot")}</span>
                </Link>
              </div>

              {!botsCollapsed && bots.length > 0 && (
                <div
                  className={cn(
                    "gap-1 px-1 pt-2 pb-3",
                    isDrawer
                      ? "flex flex-col"
                      : "grid grid-cols-3 pointer-coarse:flex pointer-coarse:flex-col",
                  )}
                >
                  {bots.map((bot) => {
                    const status = sidebarBotStatus(bot, rooms, waitingBotIds, answering);
                    const hasUnread = status === "needs" || status === "working";
                    const stoppedPill =
                      status === "paused" || status === "stopped"
                        ? botRowStatusPill(status, t)
                        : null;
                    const botAccessibleName = stoppedPill
                      ? `${bot.displayName} · ${t(status === "stopped" ? "nav.botStatusStopped" : "nav.botStatusPaused")}`
                      : bot.displayName;
                    const isCtxOpen = botCtxMenu?.botId === bot.botId;
                    const isSelectedBot = routeBotId === bot.botId;
                    const openMenuAtPoint = (anchor: HTMLElement, x: number, y: number) => {
                      lastBotMenuTriggerRef.current = anchor;
                      setBotCtxMenu({ botId: bot.botId, x, y });
                    };
                    const openMenuFromElement = (anchor: HTMLElement) => {
                      const rect = anchor.getBoundingClientRect();
                      openMenuAtPoint(anchor, rect.left, rect.bottom + 4);
                    };
                    const handleRowKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
                      if ((event.shiftKey && event.key === "F10") || event.key === "ContextMenu") {
                        event.preventDefault();
                        openMenuFromElement(event.currentTarget);
                      }
                    };
                    if (isDrawer) {
                      return (
                        <div
                          key={bot.botId}
                          data-ctx-open={isCtxOpen ? "" : undefined}
                          className={cn(
                            "flex min-w-0 items-center gap-1 rounded-[var(--r-md)] transition-colors hover:bg-[var(--hov)]",
                            isSelectedBot && "bg-[var(--sel)]",
                          )}
                        >
                          <Link
                            to="/bots/$botId"
                            params={{ botId: bot.botId }}
                            aria-label={botAccessibleName}
                            aria-current={isSelectedBot ? "page" : undefined}
                            title={botAccessibleName}
                            onContextMenu={(event) => {
                              event.preventDefault();
                              openMenuAtPoint(event.currentTarget, event.clientX, event.clientY);
                            }}
                            onKeyDown={handleRowKeyDown}
                            className="nara-focus-inset flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-[var(--r-md)] px-2 py-1 text-left"
                          >
                            <span className="relative inline-flex size-8 shrink-0 items-center justify-center">
                              <BotCharacter
                                seed={bot.avatarSeed}
                                fallbackKey={bot.botId}
                                state={BOT_CHARACTER[status]}
                                size={32}
                                ground="var(--bg)"
                                showPip={status === "working" || status === "needs"}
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
                            <span className="min-w-0 flex-1">
                              <span className="block truncate text-[length:var(--t-2xs)] leading-tight font-medium text-[var(--fg2)]">
                                {bot.displayName}
                              </span>
                              {stoppedPill && (
                                <span
                                  data-testid="sidebar-bot-status-pill"
                                  className={cn(
                                    "mt-0.5 inline-flex shrink-0 items-center rounded-full px-[var(--s1_5u)] py-0 text-[length:var(--t-3xs)] leading-tight font-medium whitespace-nowrap",
                                    stoppedPill.className,
                                  )}
                                >
                                  {stoppedPill.text}
                                </span>
                              )}
                            </span>
                          </Link>
                          <button
                            type="button"
                            data-testid={`sidebar-bot-menu-btn-${bot.botId}`}
                            aria-label={t("botMenu.menuLabel", { name: bot.displayName })}
                            aria-haspopup="menu"
                            aria-expanded={isCtxOpen}
                            onClick={(event) => {
                              event.stopPropagation();
                              openMenuFromElement(event.currentTarget);
                            }}
                            className="nara-focus-inset grid size-11 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                          >
                            <Ellipsis className="size-4" aria-hidden="true" />
                          </button>
                        </div>
                      );
                    }
                    return (
                      <div
                        key={bot.botId}
                        data-ctx-open={isCtxOpen ? "" : undefined}
                        className="group/bot-tile relative min-w-0 pointer-coarse:flex pointer-coarse:items-center pointer-coarse:gap-1"
                      >
                        <Link
                          to="/bots/$botId"
                          params={{ botId: bot.botId }}
                          aria-label={botAccessibleName}
                          aria-current={isSelectedBot ? "page" : undefined}
                          title={botAccessibleName}
                          data-ctx-open={isCtxOpen ? "" : undefined}
                          onContextMenu={(event) => {
                            event.preventDefault();
                            openMenuAtPoint(event.currentTarget, event.clientX, event.clientY);
                          }}
                          onKeyDown={handleRowKeyDown}
                          className={cn(
                            "nara-focus-inset relative flex min-w-0 flex-col items-center gap-1 rounded-[var(--r-md)] px-1 py-1.5 text-center transition-colors hover:bg-[var(--hov)] pointer-coarse:min-h-11 pointer-coarse:flex-1 pointer-coarse:flex-row pointer-coarse:gap-2 pointer-coarse:px-2 pointer-coarse:text-left",
                            isSelectedBot && "bg-[var(--sel)]",
                          )}
                        >
                          <span className="relative inline-flex size-9 shrink-0 items-center justify-center">
                            <BotCharacter
                              seed={bot.avatarSeed}
                              fallbackKey={bot.botId}
                              state={BOT_CHARACTER[status]}
                              size={36}
                              ground="var(--bg)"
                              showPip={status === "working" || status === "needs"}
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
                              "w-full text-[length:var(--t-2xs)] leading-tight font-medium text-[var(--fg2)] pointer-coarse:min-w-0 pointer-coarse:flex-1",
                              "truncate",
                            )}
                          >
                            {bot.displayName}
                          </span>
                          {stoppedPill && (
                            <span
                              data-testid="sidebar-bot-status-pill"
                              className={cn(
                                "inline-flex shrink-0 items-center rounded-full px-[var(--s1_5u)] py-0 text-[length:var(--t-3xs)] leading-tight font-medium whitespace-nowrap",
                                stoppedPill.className,
                              )}
                            >
                              {stoppedPill.text}
                            </span>
                          )}
                        </Link>
                        <button
                          type="button"
                          data-testid={`sidebar-bot-menu-btn-${bot.botId}`}
                          aria-label={t("botMenu.menuLabel", { name: bot.displayName })}
                          aria-haspopup="menu"
                          aria-expanded={isCtxOpen}
                          onClick={(event) => {
                            event.stopPropagation();
                            openMenuFromElement(event.currentTarget);
                          }}
                          className={cn(
                            "nara-focus-inset absolute top-0.5 right-0.5 grid size-6 place-items-center rounded-[var(--r-sm)] text-[var(--fg3)] transition-opacity hover:bg-[var(--s2)] hover:text-[var(--fg)] focus-visible:opacity-100 pointer-coarse:static pointer-coarse:size-11 pointer-coarse:shrink-0 pointer-coarse:opacity-100",
                            isCtxOpen
                              ? "opacity-100"
                              : "opacity-0 group-hover/bot-tile:opacity-100 group-focus-within/bot-tile:opacity-100",
                          )}
                        >
                          <Ellipsis className="size-3.5 pointer-coarse:size-4" aria-hidden="true" />
                        </button>
                      </div>
                    );
                  })}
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
                                  seed={b.avatarSeed}
                                  fallbackKey={b.botId}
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
                  fixedOrder={Boolean(term)}
                  inDrawer={isDrawer}
                />
              </section>
            )}

            <section aria-label={t("nav.projects")} className="flex flex-col gap-0.5">
              <div className="group/projects-header flex min-h-7 items-center px-2">
                <SectionLabel className="font-sans text-[length:var(--t-ui)] font-medium tracking-normal text-[var(--fg3)] normal-case">
                  <span>{t("nav.projects")}</span>
                  {others.length > 0 ? ` · ${others.length}` : ""}
                </SectionLabel>
                <div className="ml-auto flex shrink-0 items-center gap-0.5">
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        data-testid="sidebar-project-filter-btn"
                        aria-label={t("nav.filterProjects")}
                        aria-pressed={filterOpen || filter.length > 0}
                        className={cn(
                          "text-muted-foreground transition-opacity pointer-coarse:size-11 pointer-coarse:opacity-100",
                          filterOpen || filter.length > 0
                            ? "opacity-100"
                            : "opacity-0 group-hover/projects-header:opacity-100 group-focus-within/projects-header:opacity-100",
                        )}
                        onMouseDown={(event) => {
                          if (filterOpen && !filter.trim()) event.preventDefault();
                        }}
                        onClick={() => {
                          if (filterOpen && !filter.trim()) {
                            filterFocusRef.current = false;
                            setFilterOpen(false);
                            if (filter) setFilter("");
                            return;
                          }
                          const existing = document.querySelector<HTMLInputElement>(
                            '[data-testid="sidebar-filter-input"]',
                          );
                          if (existing) {
                            filterFocusRef.current = false;
                            existing.focus();
                            existing.select();
                            return;
                          }
                          filterFocusRef.current = true;
                          setFilterOpen(true);
                        }}
                      >
                        <ListFilter className="size-3.5" aria-hidden="true" />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>{t("nav.filterProjects")}</TooltipContent>
                  </Tooltip>
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        data-testid="sidebar-add-project-btn"
                        className="text-muted-foreground pointer-coarse:size-11"
                        aria-label={t("nav.addProject")}
                        onClick={() => openAddProject(true)}
                      >
                        <Plus />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>{t("nav.addProject")}</TooltipContent>
                  </Tooltip>
                </div>
              </div>
              <SortableProjectGroup
                projects={others}
                sessions={visibleSessions}
                hiddenSessionIds={pinnedIdSet}
                label={t("nav.projects")}
                fixedOrder={fixedOrder || Boolean(term) || folded}
                inDrawer={isDrawer}
                visible={
                  folded
                    ? (project, index) => index < 4 || project.id === selectedProjectId
                    : undefined
                }
              />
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
                const effectiveCollapsed = generalChatsCollapsed && !term;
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
        <div
          data-testid="sidebar-pinned-footer"
          className="mt-1 flex shrink-0 flex-col gap-0.5 border-t border-[var(--line)] pt-2"
        >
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
      )}
      {botCtxMenu &&
        (() => {
          const target = bots.find((item) => item.botId === botCtxMenu.botId);
          if (!target) return null;
          return (
            <DsContextMenu
              open
              x={botCtxMenu.x}
              y={botCtxMenu.y}
              entries={buildBotContextMenuEntries({
                target: {
                  botId: target.botId,
                  name: target.displayName,
                  autonomyLevel: target.autonomyLevel ?? 0,
                  paused: target.state === "paused",
                  estopped: target.state === "estopped",
                  archived: target.state === "archived",
                },
                t,
                viewOnly,
                offline: disconnected,
                estopActive,
                onOpenChat: () => {
                  onClose?.();
                  void navigate({ to: "/bots/$botId", params: { botId: target.botId } });
                },
                onCopyId: () => {
                  void navigator.clipboard?.writeText(target.botId);
                },
                onSetAutonomy: (level) => {
                  void patchSidebarBot(target.botId, { autonomyLevel: level });
                },
                onOpenSettings: () => {
                  onClose?.();
                  void navigate({
                    to: "/bots/$botId",
                    params: { botId: target.botId },
                    search: { settings: true },
                  });
                },
                onTogglePause: () => {
                  if (target.state === "paused" || target.state === "estopped") {
                    void patchSidebarBot(target.botId, { state: "active" });
                  } else {
                    requestPause(target.botId);
                  }
                },
                onDelete: () => {
                  requestArchive(target.botId);
                },
              })}
              onClose={() => setBotCtxMenu(null)}
            />
          );
        })()}
      {confirmDialog}
    </aside>
  );
}
