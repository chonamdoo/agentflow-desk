import { isBotEnvelope } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import {
  Activity,
  Calendar,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  FolderPlus,
  GitBranch,
  Home,
  Link2,
  MessageSquare,
  PanelLeftClose,
  Pause,
  Pin,
  Play,
  Plus,
  Search,
  Settings,
  Users,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { BotCharacter, type BotCharacterState } from "@/components/bots/bot-character";
import type { BotApiSummaryRow } from "@/components/bots/bots-api";
import { Hotkey, SectionLabel } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { DsContextMenu, type DsContextMenuEntry } from "@/components/ui/context-menu";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { isMockMode, serverOrigin, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { splitPinned } from "@/lib/project-order";
import { useSnapshot } from "@/lib/queries";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { shellMetrics, sidebarPalette } from "@/lib/shell-metrics";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { Logo } from "../logo";
import { NavRow, rowBase } from "./nav-row";
import { SortableProjectGroup } from "./project-list";
import { SidebarFooter } from "./sidebar-footer";
import { SidebarUpdateNotice } from "./sidebar-update-notice";
import { SubscriptionStrip } from "./subscription-strip";

const SIDEBAR_BOTS_QUERY_KEY = ["shell", "sidebar-bots"] as const;
const NON_ACTIONABLE_INBOX_KINDS = new Set(["message", "automation_result"]);

interface SidebarBotRoom {
  readonly roomId: string;
  readonly name: string;
  readonly memberCount: number;
  readonly activeChainStatus:
    | "idle"
    | "running"
    | "completed"
    | "halted"
    | "archived"
    | "halted_loop";
}

interface SidebarBotsData {
  readonly bots: readonly BotApiSummaryRow[];
  readonly rooms: readonly SidebarBotRoom[];
  readonly pendingApprovals: number;
}

async function fetchSidebarBotsData(): Promise<SidebarBotsData> {
  try {
    const [botsRes, roomsRes, approvalsRes] = await Promise.all([
      fetch(`${serverOrigin}/api/bots`, { credentials: "include" }),
      fetch(`${serverOrigin}/api/bots/rooms`, { credentials: "include" }),
      fetch(`${serverOrigin}/api/bots/approvals`, { credentials: "include" }),
    ]);
    const botsJson = botsRes.ok
      ? ((await botsRes.json().catch(() => null)) as { bots?: BotApiSummaryRow[] } | null)
      : null;
    const roomsJson = roomsRes.ok
      ? ((await roomsRes.json().catch(() => null)) as { rooms?: SidebarBotRoom[] } | null)
      : null;
    const approvalsJson = approvalsRes.ok
      ? ((await approvalsRes.json().catch(() => null)) as { cards?: unknown[] } | null)
      : null;
    return {
      bots: Array.isArray(botsJson?.bots) ? botsJson.bots : [],
      rooms: Array.isArray(roomsJson?.rooms) ? roomsJson.rooms : [],
      pendingApprovals: Array.isArray(approvalsJson?.cards) ? approvalsJson.cards.length : 0,
    };
  } catch {
    return { bots: [], rooms: [], pendingApprovals: 0 };
  }
}

function sidebarBotCharacterState(state: string): BotCharacterState {
  const normalized = state.toLowerCase();
  if (
    normalized === "running" ||
    normalized === "executing" ||
    normalized === "thinking" ||
    normalized === "browsing" ||
    normalized === "delegating"
  ) {
    return "WORKING";
  }
  if (
    normalized === "needs_you" ||
    normalized === "waiting_approval" ||
    normalized === "waiting_human_wall" ||
    normalized === "waiting"
  ) {
    return "NEEDS_YOU";
  }
  if (normalized === "estopped") return "ESTOPPED";
  if (normalized === "blocked") return "BLOCKED";
  if (normalized === "paused") return "PAUSED";
  return "IDLE";
}

function botRowStatusPill(
  state: string,
  t: ReturnType<typeof useI18n>["t"],
): { text: string; className: string } | null {
  const normalized = state.toLowerCase();
  if (
    normalized === "running" ||
    normalized === "executing" ||
    normalized === "thinking" ||
    normalized === "browsing" ||
    normalized === "delegating"
  ) {
    return {
      text: `● ${t("nav.botStatusWorking")}`,
      className:
        "bg-[color-mix(in_oklch,var(--running,var(--status-running))_15%,transparent)] text-[var(--running,var(--status-running))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--running,var(--status-running))_30%,transparent)]",
    };
  }
  if (
    normalized === "needs_you" ||
    normalized === "waiting_approval" ||
    normalized === "waiting_human_wall" ||
    normalized === "waiting"
  ) {
    return {
      text: `⚠ ${t("nav.botStatusNeeds")}`,
      className:
        "bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_15%,transparent)] text-[var(--needs,var(--status-waiting))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_30%,transparent)]",
    };
  }
  if (normalized === "paused" || normalized === "estopped") {
    return {
      text: `⏸ ${t("nav.botStatusPaused")}`,
      className:
        "bg-[color-mix(in_oklch,var(--refusal,var(--muted-foreground))_15%,transparent)] text-[var(--refusal,var(--muted-foreground))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--refusal,var(--muted-foreground))_30%,transparent)]",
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
      className="flex min-w-0 flex-1 items-center gap-1 rounded-[var(--r-xs)] py-0.5 pr-1 text-left text-muted-foreground transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring focus-visible:outline-none"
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
  enableLiveBots = !isMockMode && import.meta.env.MODE !== "test",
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
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);
  const attemptedPmEnsureRef = useRef<Set<string>>(new Set());
  const { projectId, sessionId } = useParams({ strict: false });
  const [filter, setFilter] = useState("");
  const [showProjects, setShowProjects] = useState(false);
  const [botsCollapsed, setBotsCollapsed] = useState(false);
  const [roomsCollapsed, setRoomsCollapsed] = useState(false);
  const [botCtxMenu, setBotCtxMenu] = useState<{
    bot: BotApiSummaryRow;
    x: number;
    y: number;
  } | null>(null);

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

  const botsQuery = useQuery({
    queryKey: SIDEBAR_BOTS_QUERY_KEY,
    queryFn: fetchSidebarBotsData,
    enabled: enableLiveBots,
    staleTime: 15_000,
    retry: false,
  });

  useEffect(() => {
    if (!enableLiveBots) return;
    const refresh = () => {
      void queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
    };
    const offBot = onBotEvent(refresh);
    const offLive = onLiveEvent((env) => {
      if (isBotEnvelope(env)) refresh();
    });
    return () => {
      offBot();
      offLive();
    };
  }, [enableLiveBots, queryClient]);

  const actionableInbox =
    data?.inbox.filter((i) => i.status === "open" && !NON_ACTIONABLE_INBOX_KINDS.has(i.kind)) ?? [];
  const totalConfirmCount = actionableInbox.length + (botsQuery.data?.pendingApprovals ?? 0);
  const fixedOrder = Boolean(data?.af?.projects.length);
  const term = filter.trim().toLowerCase();
  const allProjects = data?.projects ?? [];
  const projects = term
    ? allProjects.filter((project) => project.name.toLowerCase().includes(term))
    : allProjects;
  const { pinned, others } = fixedOrder ? { pinned: [], others: projects } : splitPinned(projects);
  const bots = botsQuery.data?.bots ?? [];
  const rooms = botsQuery.data?.rooms ?? [];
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
      className="flex h-full shrink-0 flex-col overflow-hidden border-r border-line bg-[var(--shell-sidebar-light)] text-sidebar-foreground dark:bg-[var(--shell-sidebar-dark)]"
    >
      <div
        style={{
          height: shellMetrics.headerHeight,
          paddingInline: shellMetrics.sidebar.brandInset,
        }}
        className="flex shrink-0 items-center gap-[var(--s2_5u)] border-b border-line"
      >
        <Logo tile size={shellMetrics.sidebar.logo} />
        <span className="min-w-0 truncate text-[length:var(--t-h2)] font-bold tracking-[-0.04em] text-foreground">
          AgentFlow
        </span>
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
      </div>

      <div className="mx-[var(--s3u)] mt-[var(--s3u)] flex shrink-0 items-center rounded-xl border border-line bg-[var(--s2)] focus-within:ring-2 focus-within:ring-[var(--ring)]">
        <button
          type="button"
          data-testid="sidebar-search-btn"
          onClick={(event) => openPalette(true, event.currentTarget)}
          className="grid size-9 shrink-0 place-items-center rounded-[var(--r-sm)] outline-none focus-visible:bg-[var(--s2)] max-md:size-11 pointer-coarse:size-11"
          aria-label={t("nav.search")}
          title={t("nav.searchTip", { shortcut: formatCombo(shortcut("palette").combo) })}
        >
          <Search className="size-4" />
        </button>
        <input
          type="search"
          data-testid="sidebar-filter-input"
          className="min-w-0 flex-1 self-stretch bg-transparent pr-[var(--s2u)] text-[length:var(--t-ui)] outline-none"
          aria-label={t("nav.filterProjects")}
          placeholder={t("nav.filterProjects")}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
        />
        <Hotkey
          keys={formatCombo(shortcut("filterSidebar").combo)}
          className="mr-[var(--s2_5u)] shrink-0"
        />
      </div>
      <nav
        className="flex flex-col px-[var(--s3u)] pt-[var(--s2_5u)] [--wash:var(--tile-bg)] [--on-wash:var(--tile-fg)]"
        data-testid="sidebar-tree-root"
      >
        <NavRow href="/" link={{ to: "/" }}>
          <Home className="size-4 shrink-0 text-muted-foreground" data-testid="sidebar-home" />
          <span className="min-w-0 flex-1 truncate font-medium">{t("nav.home")}</span>
        </NavRow>
        <NavRow href="/inbox" link={{ to: "/inbox" }}>
          <CheckCircle2
            className="size-4 shrink-0 text-muted-foreground"
            data-testid="sidebar-inbox"
          />
          <span className="min-w-0 flex-1 truncate font-medium">{t("nav.inbox")}</span>
          {totalConfirmCount > 0 && (
            <span
              data-testid="sidebar-inbox-total-badge"
              className="flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full bg-[var(--needs,var(--status-waiting))] px-1.5 font-mono text-3xs font-semibold text-[var(--ember-ink,#181410)] tabular-nums"
            >
              {totalConfirmCount}
            </span>
          )}
        </NavRow>
        <NavRow href="/channels" link={{ to: "/channels" }}>
          <Link2 className="size-4 shrink-0" />
          <span className="min-w-0 flex-1 truncate">{t("nav.channels")}</span>
        </NavRow>
        <NavRow href="/settings#af-workflow" link={{ to: "/settings", hash: "af-workflow" }}>
          <GitBranch
            className="size-4 shrink-0 text-muted-foreground"
            data-testid="sidebar-workflows"
          />
          <span className="min-w-0 flex-1 truncate font-medium">작업 흐름</span>
        </NavRow>
        <NavRow href="/schedules" link={{ to: "/schedules" }}>
          <Calendar
            className="size-4 shrink-0 text-muted-foreground"
            data-testid="sidebar-schedules"
          />
          <span className="min-w-0 flex-1 truncate font-medium">{t("nav.schedules")}</span>
        </NavRow>
        <NavRow href="/health-studio" link={{ to: "/health-studio" }}>
          <Activity
            className="size-4 shrink-0 text-muted-foreground"
            data-testid="sidebar-health-studio"
          />
          <span className="min-w-0 flex-1 truncate font-medium">{t("nav.healthStudio")}</span>
        </NavRow>
        <NavRow href="/bots" link={{ to: "/bots" }}>
          <Users className="size-4 shrink-0" />
          <span className="min-w-0 flex-1 truncate">{t("nav.botsAndRooms")}</span>
        </NavRow>
      </nav>

      <ScrollArea
        data-testid="sidebar-projects"
        className="mt-2 min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]]:scroll-pb-10 [&_[data-slot=scroll-area-viewport]>div]:block!"
      >
        <div className="flex min-w-0 flex-col gap-3 px-[var(--s3u)] pb-[calc(var(--s7u)+var(--s2u))]">
          {pinned.length > 0 && (
            <section aria-label={t("nav.pinnedProjects")} className="flex flex-col gap-0.5">
              <div className="flex h-7 items-center gap-1.5 pt-1 pl-2">
                <Pin className="size-3 text-muted-foreground/70" />
                <SectionLabel>{t("nav.pinned")}</SectionLabel>
              </div>
              <SortableProjectGroup
                projects={pinned}
                sessions={data?.sessions ?? []}
                label={t("nav.pinned")}
                fixedOrder={Boolean(term)}
              />
            </section>
          )}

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
              sessions={data?.sessions ?? []}
              label={t("nav.projects")}
              fixedOrder={fixedOrder || Boolean(term) || folded}
              visible={
                folded
                  ? (project, index) => index < 4 || project.id === selectedProjectId
                  : undefined
              }
            />
            {compact && (
              <button
                type="button"
                className={cn(rowBase, "text-[length:var(--t-ui)] text-[var(--e810-accent)]")}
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
                onClick={() => openAddProject(true)}
                className={cn(rowBase, "text-muted-foreground")}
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
                  const pill = botRowStatusPill(bot.state, t);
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
                        seed={`${bot.botId}:${bot.displayName}`}
                        state={sidebarBotCharacterState(bot.state)}
                        size={18}
                        ground="var(--sunk, var(--sidebar))"
                      />
                      <span className="min-w-0 flex-1 truncate font-medium">{bot.displayName}</span>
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
                    room.activeChainStatus === "running" ? botRowStatusPill("running", t) : null;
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

      <SidebarUpdateNotice />

      <div className="flex flex-col gap-[var(--s0_5u)] border-t border-[var(--line,var(--sidebar-border))] px-[var(--s3u)] py-[var(--s2u)]">
        <NavRow
          href="/settings"
          exact={false}
          link={{ to: "/settings/$section", params: { section: "general" } }}
        >
          <Settings
            className="size-4 shrink-0 text-muted-foreground"
            data-testid="sidebar-settings-link"
          />
          <span className="min-w-0 flex-1 truncate">{t("footer.settings")}</span>
        </NavRow>
      </div>

      <SidebarFooter />
      <SubscriptionStrip activeId={selectedSession?.accountId} />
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
                  void patchSidebarBot(target.botId, {
                    state: isPaused ? "active" : "paused",
                  });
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
