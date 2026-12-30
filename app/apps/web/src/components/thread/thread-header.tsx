import { type ForkOrigin, isEverydaySession, type Session } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowRightLeft,
  FolderTree,
  GitBranch,
  GitFork,
  MessageSquareText,
  MoreHorizontal,
  PanelRight,
  ScanSearch,
  Shield,
} from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { Hotkey } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { RoleBadge } from "@/components/orchestration/role-badge";
import { useStartFresh } from "@/components/orchestration/start-fresh";
import {
  TodayUsageLink,
  useRegisterUnifiedThreadHeader,
  useWorkspaceBarState,
} from "@/components/shell/ambient-bar";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ProjectTitleMenu } from "@/components/shell/project-title-menu";
import { ArchiveSessionDialog } from "@/components/shell/sidebar/archive-open-work-list";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { SessionCostChip } from "@/components/usage/session-cost";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { copyWithFeedback } from "@/lib/copy";
import { forkOriginLabel, isHandoff, isReview, isSideChat } from "@/lib/fork-origin";
import { useI18n } from "@/lib/i18n";
import {
  fetchPmWorkTasks,
  isWorkTaskSession,
  pmWorkTasksKeys,
  readPmAnswerCountSeen,
  recordPmAnswerCountSeen,
} from "@/lib/pm-work-tasks";
import { useProject, useSession } from "@/lib/queries";
import { runnerStatusText } from "@/lib/runner-status";
import { EXPORT_HINT, useSessionActions } from "@/lib/session-actions";
import { isWorkSession } from "@/lib/session-filter";
import { hasOverviewPanel, hasRightPanel, hasSessionPanel } from "@/lib/session-workspace";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import { useLayoutStore } from "@/stores/layout";
import { resolveWorkspacePaneLayout, useLiveSurfaceStore } from "@/stores/live-surface";
import { useUiStore } from "@/stores/ui";
import { DeleteSessionDialog } from "./delete-session-dialog";
import { EverydayPromoteMenu } from "./promote-everyday";
import { SessionGithubBadges } from "./session-github-badges";

function WorkTaskBackLink({ parentSessionId }: { parentSessionId: string }) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(parentSessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(parentSessionId, signal),
    enabled,
    retry: false,
  });
  const answerCount = listQuery.data?.pm.answerCount;
  const seenCount = readPmAnswerCountSeen(parentSessionId);
  const delta = answerCount !== undefined && seenCount !== null ? answerCount - seenCount : 0;
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: parentSessionId }}
      data-testid="work-task-back-to-pm"
      onClick={() => {
        if (answerCount !== undefined) recordPmAnswerCountSeen(parentSessionId, answerCount);
      }}
      className="inline-flex min-h-9 shrink-0 items-center gap-1 rounded-[var(--r-pill)] bg-[var(--s2,var(--muted))] px-2.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg,var(--foreground))] transition-colors pointer-coarse:min-h-[var(--sz-control-lg)]"
    >
      <span>PM 대화</span>
      {delta > 0 ? (
        <span
          data-testid="work-task-back-to-pm-count"
          className="tabular-nums text-[var(--needs,var(--status-waiting))]"
        >
          +{delta}
        </span>
      ) : null}
    </Link>
  );
}

function Chip({
  icon,
  children,
  title,
  className,
}: {
  icon: React.ReactNode;
  children: React.ReactNode;
  title?: string;
  className?: string;
}) {
  return (
    <span
      title={title}
      className={cn(
        "inline-flex h-6 max-w-44 items-center gap-1.5 rounded-full bg-[var(--s2,var(--muted))] px-2.5 text-2xs text-[var(--fg3,var(--muted-foreground))] [&_svg]:size-3",
        className,
      )}
    >
      {icon}
      <span className="truncate font-mono">{children}</span>
    </span>
  );
}

function ForkedFromChip({ origin, className }: { origin: ForkOrigin; className?: string }) {
  const source = useSession(origin.sessionId);
  const { t } = useI18n();
  const title = source ? (source.title ?? source.purpose) : t("thread.anotherSession");
  const label = forkOriginLabel(origin);
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: origin.sessionId }}
      title={`${label.from} ${title}`}
      data-testid="thread-header-fork-chip"
      data-touch-target="true"
      className={cn(
        "inline-flex h-6 max-w-44 items-center gap-1.5 rounded-full bg-[var(--s2,var(--muted))] px-2.5 text-2xs text-[var(--fg3,var(--muted-foreground))] transition-colors hover:text-[var(--fg,var(--foreground))] pointer-coarse:min-h-[var(--sz-control-lg)] pointer-coarse:min-w-[var(--sz-control-lg)] [&_svg]:size-3",
        className,
      )}
    >
      {isSideChat(origin) ? (
        <MessageSquareText />
      ) : isReview(origin) ? (
        <ScanSearch />
      ) : isHandoff(origin) ? (
        <ArrowRightLeft />
      ) : (
        <GitFork />
      )}
      <span className="truncate">
        {label.chip} {title}
      </span>
    </Link>
  );
}

/**
 * Top bar of a thread: title, status, branch, worktree, cost and actions. The model and the
 * permission level live under the message box (the composer), not here, so they aren't shown
 * twice.
 */
export function ThreadHeader({
  session,
  running,
  hideProjectMenu,
  headerEnd,
}: {
  session: Session;
  running: boolean;
  hideProjectMenu?: boolean;
  headerEnd?: React.ReactNode;
}) {
  const project = useProject(session.projectId);
  const layout = useLayoutStore();
  const viewport = useViewport();
  const viewportWidth = useWindowWidth();
  const { t } = useI18n();
  const liveMirrorOpen = useLiveSurfaceStore((s) => s.open);
  const liveMirrorSessionId = useLiveSurfaceStore((s) => s.sessionId);
  const liveMirrorExpanded = useLiveSurfaceStore((s) => s.expanded);
  const liveMirrorWidth = useLiveSurfaceStore((s) => s.panelWidth);
  const sidebarForceExpanded = useLiveSurfaceStore((s) => s.sidebarForceExpanded);
  const keepRightInlineAfterMirror = useLiveSurfaceStore((s) => s.keepRightInlineAfterMirror);
  const liveMirrorActive = Boolean(liveMirrorOpen && liveMirrorSessionId === session.id);
  const hasDetailsPanel = hasRightPanel(session) || (!hideProjectMenu && hasSessionPanel(session));
  const canTogglePanel =
    hasDetailsPanel || hasOverviewPanel(session) || layout.sideChat?.parentSessionId === session.id;
  const { rightPanelLayout, liveMirrorLayout } = resolveWorkspacePaneLayout({
    viewportWidth,
    isPhone: viewport.phone,
    inlineSidebar: !viewport.drawerNav,
    railNav: viewport.railNav,
    sidebarCollapsed: layout.sidebarCollapsed,
    sidebarForceExpanded,
    savedSidebarWidth: layout.sidebarWidth,
    sheetPanels: viewport.sheetPanels,
    hasRightPanel: canTogglePanel,
    rightOpen: layout.rightOpen,
    requestedRightWidth: layout.rightWidth,
    liveMirrorActive,
    requestedMirrorWidth: liveMirrorWidth,
    keepRightInlineAfterMirror,
  });
  const liveMirrorCoversThread =
    liveMirrorActive && (liveMirrorLayout.mode === "fullscreen" || liveMirrorExpanded);
  const panelOpen = rightPanelLayout.mode === "sheet" ? layout.rightSheetOpen : layout.rightOpen;
  const togglePanel = useToggleRightPanel();
  const actions = useSessionActions(session);
  const fresh = useStartFresh(session, running);
  const registerUnifiedHeader = useRegisterUnifiedThreadHeader();
  useLayoutEffect(() => {
    if (hideProjectMenu || !registerUnifiedHeader) return;
    registerUnifiedHeader(1);
    return () => registerUnifiedHeader(-1);
  }, [hideProjectMenu, registerUnifiedHeader]);
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const openStopAll = useUiStore((s) => s.setStopAllOpen);
  const { socket, runner, estopActive, confirmCount, runningCount, afHold, limitedGrade } =
    useWorkspaceBarState();
  const [menuOpen, setMenuOpen] = useState(false);
  const actionsTriggerRef = useRef<HTMLButtonElement>(null);
  const openingDialogRef = useRef(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [archiveOpen, setArchiveOpen] = useState(false);

  const everyday = isEverydaySession(session);
  const projectMenu = !hideProjectMenu && session.role !== "orchestrator" ? project : undefined;
  const trimmedTitle = session.title?.trim();
  const normalizedTitle =
    trimmedTitle && trimmedTitle.toLowerCase() !== "orchestrator session"
      ? trimmedTitle
      : undefined;
  const rawPurpose = session.purpose.trim();
  const normalizedPurpose =
    rawPurpose && rawPurpose.toLowerCase() !== "orchestrator session"
      ? session.purpose
      : t("role.newChat");
  const title = normalizedTitle
    ? normalizedTitle
    : session.role === "orchestrator"
      ? t("role.newChat")
      : session.role === "pm"
        ? (project?.name ?? t("role.pm"))
        : normalizedPurpose;
  const connectionText =
    socket === "closed"
      ? t("ambient.offline")
      : socket === "connecting"
        ? t("ambient.connecting")
        : runningCount > 0
          ? t("ambient.workingCount", { count: runningCount })
          : t("ambient.ready");
  const connectionDotColor =
    socket === "closed"
      ? "var(--failed)"
      : socket === "connecting"
        ? "var(--needs)"
        : runningCount > 0
          ? "var(--running)"
          : "var(--fg3)";

  return (
    <header
      data-testid={viewport.phone || hideProjectMenu ? undefined : "ambient-bar"}
      data-chat-header="true"
      data-mobile-topbar={hideProjectMenu ? undefined : "true"}
      data-estop={estopActive ? "active" : "idle"}
      className={cn(
        "@container flex h-[52px] shrink-0 items-center gap-1 px-2 max-md:h-12 md:gap-2 md:pr-3 md:pl-6",
        estopActive ? "bg-[var(--halt-bg)]" : "bg-[var(--bg)]",
      )}
    >
      {!hideProjectMenu && <MobileNavButton className="ml-0" />}
      <div className="chat-head-main flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
        <div className="chat-head-title-wrap flex min-w-0 flex-1 items-baseline gap-2 overflow-hidden">
          {viewport.phone && canTogglePanel ? (
            <button
              type="button"
              onClick={() => togglePanel(!panelOpen, session.id)}
              aria-expanded={panelOpen}
              className="nara-focus-inset flex min-w-0 max-w-full items-center justify-center rounded-[var(--r-md)] px-2 py-1 text-center"
            >
              <h1
                title={title}
                className="chat-head-title min-w-0 truncate text-[length:var(--t-title)] leading-tight font-semibold text-[var(--fg)]"
              >
                {title}
              </h1>
            </button>
          ) : (
            <>
              <h1
                title={title}
                className="chat-head-title min-w-0 truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)] max-md:text-[length:var(--t-title)]"
              >
                {title}
              </h1>
              {projectMenu && (
                <span
                  title={projectMenu.name}
                  className="shrink-0 truncate text-[length:var(--t-ui)] font-normal text-[var(--fg4)] max-md:hidden"
                >
                  {projectMenu.name}
                </span>
              )}
            </>
          )}
        </div>
      </div>

      {estopActive && !(hideProjectMenu && !viewport.phone) && (
        <span
          role="status"
          data-testid="ambient-estop-latched"
          aria-label={t("ambient.estopLatched")}
          title={t("ambient.estopLatched")}
          className="inline-flex shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[var(--halt-line)] bg-[var(--halt-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--halt-ink)] max-md:px-[var(--s1_5u)] max-md:py-[var(--s1u)]"
        >
          <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
          <span className="max-md:sr-only">{t("ambient.estopLatched")}</span>
        </span>
      )}

      <div className="ml-[var(--s1u)] hidden min-w-0 shrink items-center gap-[var(--s1_5u)] overflow-hidden @[44rem]:flex">
        {session.branch && (
          <Chip
            className="hidden @[54rem]:inline-flex"
            icon={<GitBranch />}
            title={t("thread.base", { branch: session.baseBranch ?? "main" })}
          >
            {session.branch}
          </Chip>
        )}
        {session.worktreePath && (
          <Chip
            className={cn(
              "hidden @[70rem]:inline-flex",
              session.worktreeRemovedAt && "border-dashed opacity-60",
            )}
            icon={<FolderTree />}
            title={
              session.worktreeRemovedAt
                ? t("thread.worktreeCleaned", {
                    branch: session.branch ?? t("thread.itsBranch"),
                  })
                : session.worktreePath
            }
          >
            {session.worktreePath.split(/[\\/]/).at(-1)}
          </Chip>
        )}
        {session.forkedFrom && (
          <ForkedFromChip origin={session.forkedFrom} className="hidden @[48rem]:inline-flex" />
        )}
        <SessionGithubBadges session={session} className="hidden @[44rem]:inline-flex" />
      </div>

      <div
        className={cn(
          "ml-auto flex shrink-0 items-center gap-1",
          viewport.phone && "w-11 justify-end",
        )}
      >
        {headerEnd}
        {isWorkTaskSession(session) && session.parentSessionId && (
          <WorkTaskBackLink parentSessionId={session.parentSessionId} />
        )}
        {!viewport.phone && everyday && <EverydayPromoteMenu session={session} />}
        {!viewport.phone && canTogglePanel && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon"
                disabled={liveMirrorCoversThread}
                className={cn(
                  "size-11 text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]",
                  panelOpen && !liveMirrorCoversThread && "bg-[var(--s2)] text-[var(--fg)]",
                )}
                onClick={() => togglePanel(!panelOpen, session.id)}
                aria-label={t("thread.toggleRightPanel")}
                aria-expanded={panelOpen && !liveMirrorCoversThread}
              >
                <PanelRight />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("thread.rightPanelTip", { shortcut: formatCombo(shortcut("rightPanel").combo) })}
            </TooltipContent>
          </Tooltip>
        )}
        <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
          <DropdownMenuTrigger asChild>
            <Button
              ref={actionsTriggerRef}
              variant="ghost"
              size="icon"
              data-testid={hideProjectMenu ? undefined : "ambient-actions"}
              data-opens-stop-all={hideProjectMenu && !viewport.phone ? undefined : ""}
              className="size-11 text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
              aria-label={t("thread.more")}
            >
              <MoreHorizontal />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent
            align="end"
            className="w-64"
            onCloseAutoFocus={(event) => {
              if (openingDialogRef.current) {
                event.preventDefault();
                openingDialogRef.current = false;
              }
            }}
          >
            <DropdownMenuLabel
              data-testid={hideProjectMenu ? undefined : "ambient-connection-menu"}
              aria-label={t("ambient.connectionMenu")}
              className="flex flex-col gap-[var(--s1u)] px-[var(--s2u)] py-[var(--s1_5u)] font-normal"
            >
              <span className="flex items-center justify-between gap-[var(--s2u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg)]">
                <span className="inline-flex min-w-0 items-center gap-[var(--s1_5u)]">
                  <span
                    className="size-[calc(var(--s2u)-var(--shell-stroke))] shrink-0 rounded-[var(--r-pill)]"
                    style={{ background: connectionDotColor }}
                  />
                  <span className="truncate">{connectionText}</span>
                </span>
                <span className="shrink-0 rounded-[var(--r-pill)] bg-[var(--wash)] px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-3xs)] font-medium text-[var(--on-wash)]">
                  {runnerStatusText(socket, runner).label}
                </span>
              </span>
            </DropdownMenuLabel>
            <div className="px-[var(--s2u)] pb-[var(--s1_5u)] text-[length:var(--t-2xs)]">
              <TodayUsageLink
                enabled={menuOpen}
                data-testid="connection-today"
                onSelect={() => setMenuOpen(false)}
              />
            </div>
            <DropdownMenuItem
              data-testid={hideProjectMenu ? undefined : "ambient-palette-trigger"}
              onSelect={() => {
                openingDialogRef.current = true;
                openPalette(true, actionsTriggerRef.current);
              }}
            >
              <span className="min-w-0 flex-1">{t("nav.search")}</span>
              <Hotkey keys={formatCombo(shortcut("palette").combo)} />
            </DropdownMenuItem>
            {confirmCount > 0 && (
              <DropdownMenuItem asChild>
                <Link to="/inbox" data-testid="ambient-needs-you">
                  <span className="min-w-0 flex-1">
                    {t("ambient.needsYou", { count: confirmCount })}
                  </span>
                </Link>
              </DropdownMenuItem>
            )}
            <DropdownMenuItem asChild>
              <Link to="/settings/$section" params={{ section: "network" }}>
                <span className="min-w-0 flex-1">{t("ambient.deviceSettings")}</span>
              </Link>
            </DropdownMenuItem>
            <DropdownMenuItem asChild>
              <Link to="/channels">
                <span className="min-w-0 flex-1">{t("ambient.channelSettings")}</span>
              </Link>
            </DropdownMenuItem>
            {(afHold || limitedGrade) && (
              <div className="flex flex-wrap items-center gap-[var(--s1u)] px-[var(--s2u)] py-[var(--s1u)]">
                {afHold && (
                  <span
                    data-testid="ambient-hold-chip"
                    className="inline-flex items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-3xs)] font-medium text-[var(--warn)]"
                  >
                    {t("ambient.hold", { mode: afHold.mode })}
                  </span>
                )}
                {limitedGrade && (
                  <span
                    data-testid="ambient-scope-grade"
                    className="inline-flex items-center gap-[var(--s1u)] rounded-[var(--r-pill)] bg-[var(--s2)] px-[var(--s2u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-3xs)] text-[var(--fg3)]"
                  >
                    <Shield className="size-3 shrink-0" />
                    <span>{t("ambient.grade", { grade: limitedGrade })}</span>
                  </span>
                )}
              </div>
            )}
            <DropdownMenuSeparator />
            {actions.canPin && (
              <DropdownMenuItem
                data-testid="thread-pin-session"
                disabled={actions.pinPending}
                onSelect={actions.togglePin}
              >
                {actions.pinned ? t("sessionMenu.unpin") : t("sessionMenu.pin")}
              </DropdownMenuItem>
            )}
            {session.branch && (
              <DropdownMenuItem
                onSelect={() =>
                  void copyWithFeedback(session.branch ?? "", t("thread.branchCopied"))
                }
              >
                {t("thread.copyBranch")}
              </DropdownMenuItem>
            )}
            <DropdownMenuSub>
              <DropdownMenuSubTrigger>{t("sessionMenu.export")}</DropdownMenuSubTrigger>
              <DropdownMenuSubContent>
                <DropdownMenuItem onSelect={actions.copyMarkdown}>
                  <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                    {t("thread.copyMarkdown")}
                    <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                      {EXPORT_HINT}
                    </span>
                  </span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={actions.downloadMarkdown}>
                  <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                    {t("thread.downloadMarkdown")}
                    <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                      {EXPORT_HINT}
                    </span>
                  </span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={actions.copyJson} data-testid="thread-copy-json">
                  <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                    {t("thread.copyJson")}
                    <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                      {EXPORT_HINT}
                    </span>
                  </span>
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={actions.downloadJson}
                  data-testid="thread-download-json"
                >
                  <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                    {t("thread.downloadJson")}
                    <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                      {EXPORT_HINT}
                    </span>
                  </span>
                </DropdownMenuItem>
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            {!everyday && hasDetailsPanel && (
              <DropdownMenuItem onSelect={() => layout.openRightTab("details")}>
                {t("thread.sessionDetails")}
              </DropdownMenuItem>
            )}
            {!everyday && actions.canFork && (
              <DropdownMenuItem
                disabled={actions.forkBlocked !== null}
                title={actions.forkBlocked ?? undefined}
                onSelect={actions.fork}
              >
                <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                  {t("thread.forkSession")}
                  <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                    {actions.forkBlocked ?? t("thread.forkHint")}
                  </span>
                </span>
              </DropdownMenuItem>
            )}
            {!everyday && actions.canHandoff && (
              <DropdownMenuItem
                disabled={actions.handoffBlocked !== null}
                title={actions.handoffBlocked ?? undefined}
                onSelect={() => actions.handoff()}
              >
                <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                  {t("thread.handoff")}
                  <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                    {actions.handoffBlocked ?? t("thread.handoffHint")}
                  </span>
                </span>
              </DropdownMenuItem>
            )}
            {!everyday && actions.canReview && (
              <DropdownMenuItem
                disabled={actions.reviewBlocked !== null}
                title={actions.reviewBlocked ?? undefined}
                onSelect={() => actions.review()}
              >
                <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                  {t("thread.review")}
                  <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                    {actions.reviewBlocked ?? t("thread.reviewHint")}
                  </span>
                </span>
              </DropdownMenuItem>
            )}
            {actions.canMakeAutomation && (
              <DropdownMenuItem onSelect={actions.makeAutomation}>
                {t("thread.makeAutomation")}
              </DropdownMenuItem>
            )}
            {fresh.available && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  disabled={fresh.blocked !== null}
                  title={fresh.blocked ?? undefined}
                  onSelect={() => {
                    openingDialogRef.current = true;
                    fresh.open();
                  }}
                >
                  <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                    {t("thread.startFresh")}
                    <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                      {fresh.blocked ?? t("thread.startFreshHint")}
                    </span>
                  </span>
                </DropdownMenuItem>
              </>
            )}
            {(session.role === "agent" || actions.canDelete) && <DropdownMenuSeparator />}
            {session.role === "agent" && (
              <>
                {actions.archived ? (
                  <DropdownMenuItem onSelect={actions.unarchive}>
                    {t("thread.unarchive")}
                  </DropdownMenuItem>
                ) : (
                  <DropdownMenuItem
                    data-testid="thread-archive-session"
                    onSelect={() => {
                      openingDialogRef.current = true;
                      setArchiveOpen(true);
                    }}
                  >
                    {t("thread.archiveSession")}
                  </DropdownMenuItem>
                )}
                {actions.canStop && (
                  <DropdownMenuItem variant="destructive" onSelect={actions.stop}>
                    {t("thread.stopSession")}
                  </DropdownMenuItem>
                )}
              </>
            )}
            {actions.canDelete && (
              <DropdownMenuItem
                variant="destructive"
                disabled={actions.deleteBlocked !== null}
                title={actions.deleteBlocked ?? undefined}
                data-testid="thread-delete-session"
                onSelect={() => {
                  openingDialogRef.current = true;
                  setDeleteOpen(true);
                }}
              >
                <span className="flex min-w-0 flex-col py-[var(--s0_5u)]">
                  {t("sessionMenu.delete")}
                  {actions.deleteBlocked && (
                    <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                      {actions.deleteBlocked}
                    </span>
                  )}
                </span>
              </DropdownMenuItem>
            )}
            <DropdownMenuSeparator />
            <DropdownMenuItem
              data-testid={hideProjectMenu ? undefined : "ambient-estop-btn"}
              variant="destructive"
              onSelect={() => {
                openingDialogRef.current = true;
                openStopAll(true);
              }}
            >
              {estopActive ? t("ambient.releaseEstop") : t("ambient.estop")}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        {deleteOpen ? (
          <DeleteSessionDialog
            session={session}
            title={session.title ?? session.purpose}
            actions={actions}
            onClose={() => setDeleteOpen(false)}
          />
        ) : null}
        <ArchiveSessionDialog
          sessionId={session.id}
          projectId={session.projectId}
          title={session.title ?? session.purpose}
          session={session}
          active
          open={archiveOpen}
          onOpenChange={setArchiveOpen}
        />
        {fresh.dialog}
      </div>
    </header>
  );
}
