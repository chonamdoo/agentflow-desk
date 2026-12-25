import { type ForkOrigin, isEverydaySession, type Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  Archive,
  ArchiveRestore,
  ArrowRightLeft,
  Bot,
  ClipboardCopy,
  Copy,
  FileCode2,
  FileDown,
  FolderTree,
  GitBranch,
  GitFork,
  MessageSquareText,
  MoreHorizontal,
  PanelRight,
  RotateCcw,
  ScanSearch,
  Trash2,
  Workflow,
  X,
} from "lucide-react";
import { useState } from "react";
import { StatusDot } from "@/components/common/status-dot";
import { RoleBadge } from "@/components/orchestration/role-badge";
import { useStartFresh } from "@/components/orchestration/start-fresh";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { ProjectTitleMenu } from "@/components/shell/project-title-menu";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { SessionCostChip } from "@/components/usage/session-cost";
import { copyWithFeedback } from "@/lib/copy";
import { forkOriginLabel, isHandoff, isReview, isSideChat } from "@/lib/fork-origin";
import { useI18n } from "@/lib/i18n";
import { useProject, useSession } from "@/lib/queries";
import { EXPORT_HINT, useSessionActions } from "@/lib/session-actions";
import { hasRightPanel } from "@/lib/session-workspace";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import { resolveRightPanelLayout, useLayoutStore } from "@/stores/layout";
import { EverydayPromoteMenu } from "./promote-everyday";
import { SessionGithubBadges } from "./session-github-badges";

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
        "inline-flex h-6 max-w-44 items-center gap-1.5 rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2.5 text-2xs text-[var(--fg3,var(--muted-foreground))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))] [&_svg]:size-3",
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
        "inline-flex h-6 max-w-44 items-center gap-1.5 rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2.5 text-2xs text-[var(--fg3,var(--muted-foreground))] transition-colors hover:border-[var(--line-2,var(--border))] hover:text-[var(--fg,var(--foreground))] pointer-coarse:min-h-[var(--sz-control-lg)] pointer-coarse:min-w-[var(--sz-control-lg)] [&_svg]:size-3",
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
}: {
  session: Session;
  running: boolean;
  hideProjectMenu?: boolean;
}) {
  const project = useProject(session.projectId);
  const layout = useLayoutStore();
  const viewport = useViewport();
  const viewportWidth = useWindowWidth();
  const { t } = useI18n();
  const rightPanelLayout = resolveRightPanelLayout({
    viewportWidth,
    inlineSidebar: !viewport.drawerNav,
    sidebarCollapsed: viewport.railNav || layout.sidebarCollapsed,
    sidebarWidth: layout.sidebarWidth,
    requestedRightWidth: layout.rightWidth,
    sheetPanels: viewport.sheetPanels,
  });
  const panelOpen = rightPanelLayout.mode === "sheet" ? layout.rightSheetOpen : layout.rightOpen;
  const togglePanel = useToggleRightPanel();
  // Stop, archive and unarchive are shared with the sidebar's session row menu.
  const actions = useSessionActions(session);
  // The orchestrator and the PMs start over instead of being archived (§8.1).
  const fresh = useStartFresh(session, running);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const everyday = isEverydaySession(session);
  const projectMenu =
    viewport.phone && !hideProjectMenu && session.role !== "orchestrator" ? project : undefined;
  const title =
    session.role === "orchestrator"
      ? t("role.orchestrator")
      : session.role === "pm"
        ? t("role.pm")
        : (session.title ?? session.purpose);

  return (
    <header className="@container flex h-12 shrink-0 items-center gap-2.5 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/80 px-4">
      <MobileNavButton />
      {session.role === "agent" ? (
        <StatusDot status={session.status} />
      ) : (
        <RoleBadge role={session.role} short />
      )}
      <div className="flex min-w-0 shrink items-baseline gap-2 overflow-hidden sm:min-w-[10rem]">
        {projectMenu && (
          <ProjectTitleMenu
            project={projectMenu}
            className={cn(
              "text-[length:var(--t-ui)]",
              session.role !== "pm" && "max-w-[45%] shrink-0",
            )}
          />
        )}
        <h1
          className={cn(
            "min-w-0 truncate text-[length:var(--t-body)] font-medium",
            projectMenu && session.role === "pm" && "sr-only",
          )}
        >
          {title}
        </h1>
        <span
          className={cn(
            "shrink-0 text-2xs",
            session.status === "waiting" ? "text-status-waiting" : "text-muted-foreground",
          )}
        >
          {t(`details.status.${session.status}`)}
          {session.archivedAt && t("thread.archivedSuffix")}
        </span>
      </div>

      <div className="ml-1 hidden min-w-0 shrink items-center gap-1.5 overflow-hidden @[36rem]:flex">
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
        {/* Agents show their model and permissions under the message box; the PM and the
            orchestrator have no permission picker there, so their read-only badge stays. */}
        <SessionGithubBadges session={session} className="hidden @[44rem]:inline-flex" />
      </div>

      <div className="ml-auto flex shrink-0 items-center gap-0.5">
        <SessionCostChip sessionId={session.id} className="mr-(--s1u) shrink-0 px-(--s2u)" />
        {everyday && <EverydayPromoteMenu session={session} />}
        {(hasRightPanel(session) || layout.sideChat?.parentSessionId === session.id) && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className={cn("text-muted-foreground", panelOpen && "bg-accent text-foreground")}
                onClick={() => togglePanel(!panelOpen, session.id)}
                aria-label={t("thread.toggleRightPanel")}
              >
                <PanelRight />
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {t("thread.rightPanelTip", { shortcut: formatCombo(shortcut("rightPanel").combo) })}
            </TooltipContent>
          </Tooltip>
        )}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon-sm"
              className="text-muted-foreground"
              aria-label={t("thread.more")}
            >
              <MoreHorizontal />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-60">
            {session.branch && (
              <DropdownMenuItem
                onSelect={() =>
                  void copyWithFeedback(session.branch ?? "", t("thread.branchCopied"))
                }
              >
                <Copy /> {t("thread.copyBranch")}
              </DropdownMenuItem>
            )}
            <DropdownMenuItem onSelect={actions.copyMarkdown}>
              <ClipboardCopy />
              <span className="flex min-w-0 flex-col">
                {t("thread.copyMarkdown")}
                <span className="text-2xs text-muted-foreground">{EXPORT_HINT}</span>
              </span>
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={actions.downloadMarkdown}>
              <FileDown />
              <span className="flex min-w-0 flex-col">
                {t("thread.downloadMarkdown")}
                <span className="text-2xs text-muted-foreground">{EXPORT_HINT}</span>
              </span>
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={actions.copyJson} data-testid="thread-copy-json">
              <FileCode2 />
              <span className="flex min-w-0 flex-col">
                {t("thread.copyJson")}
                <span className="text-2xs text-muted-foreground">{EXPORT_HINT}</span>
              </span>
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={actions.downloadJson} data-testid="thread-download-json">
              <FileDown />
              <span className="flex min-w-0 flex-col">
                {t("thread.downloadJson")}
                <span className="text-2xs text-muted-foreground">{EXPORT_HINT}</span>
              </span>
            </DropdownMenuItem>
            {!everyday && (
              <DropdownMenuItem onSelect={() => layout.openRightTab("details")}>
                <Bot /> {t("thread.sessionDetails")}
              </DropdownMenuItem>
            )}
            {!everyday && actions.canFork && (
              <DropdownMenuItem
                disabled={actions.forkBlocked !== null}
                title={actions.forkBlocked ?? undefined}
                onSelect={actions.fork}
              >
                <GitFork />
                <span className="flex min-w-0 flex-col">
                  {t("thread.forkSession")}
                  <span className="text-2xs text-muted-foreground">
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
                <ArrowRightLeft />
                <span className="flex min-w-0 flex-col">
                  {t("thread.handoff")}
                  <span className="text-2xs text-muted-foreground">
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
                <ScanSearch />
                <span className="flex min-w-0 flex-col">
                  {t("thread.review")}
                  <span className="text-2xs text-muted-foreground">
                    {actions.reviewBlocked ?? t("thread.reviewHint")}
                  </span>
                </span>
              </DropdownMenuItem>
            )}
            {actions.canMakeAutomation && (
              <DropdownMenuItem onSelect={actions.makeAutomation}>
                <Workflow /> {t("thread.makeAutomation")}
              </DropdownMenuItem>
            )}
            {fresh.available && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  disabled={fresh.blocked !== null}
                  title={fresh.blocked ?? undefined}
                  onSelect={fresh.open}
                >
                  <RotateCcw />
                  <span className="flex min-w-0 flex-col">
                    {t("thread.startFresh")}
                    <span className="text-2xs text-muted-foreground">
                      {fresh.blocked ?? t("thread.startFreshHint")}
                    </span>
                  </span>
                </DropdownMenuItem>
              </>
            )}
            {session.role === "agent" && (
              <>
                <DropdownMenuSeparator />
                {actions.archived ? (
                  <DropdownMenuItem onSelect={actions.unarchive}>
                    <ArchiveRestore /> {t("thread.unarchive")}
                  </DropdownMenuItem>
                ) : (
                  <DropdownMenuItem onSelect={actions.archive}>
                    <Archive /> {t("thread.archiveSession")}
                  </DropdownMenuItem>
                )}
                {/* Only while a turn runs or a question is open, like the sidebar's row menu:
                    stopping a finished session would overwrite its outcome. */}
                {actions.canStop && (
                  <DropdownMenuItem variant="destructive" onSelect={actions.stop}>
                    <X /> {t("thread.stopSession")}
                  </DropdownMenuItem>
                )}
              </>
            )}
            {actions.canDelete && (
              <>
                {session.role !== "agent" && <DropdownMenuSeparator />}
                <DropdownMenuItem
                  variant="destructive"
                  disabled={actions.deleteBlocked !== null}
                  title={actions.deleteBlocked ?? undefined}
                  data-testid="thread-delete-session"
                  onSelect={() => {
                    setDeleteError(null);
                    setDeleteOpen(true);
                  }}
                >
                  <Trash2 />
                  <span className="flex min-w-0 flex-col">
                    {t("sessionMenu.delete")}
                    {actions.deleteBlocked && (
                      <span className="text-2xs text-muted-foreground">
                        {actions.deleteBlocked}
                      </span>
                    )}
                  </span>
                </DropdownMenuItem>
              </>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
        <AlertDialog
          open={deleteOpen}
          onOpenChange={(nextOpen) => {
            if (!actions.deleting) {
              setDeleteOpen(nextOpen);
              if (!nextOpen) setDeleteError(null);
            }
          }}
        >
          <AlertDialogContent data-testid={`thread-permanent-delete-dialog-${session.id}`}>
            <AlertDialogHeader>
              <AlertDialogTitle>{t("sessionMenu.deleteTitle")}</AlertDialogTitle>
              <AlertDialogDescription>
                <strong className="line-clamp-2 wrap-anywhere font-semibold text-foreground">
                  {session.title ?? session.purpose}
                </strong>
                {" — "}
                {t("sessionMenu.deleteBody")}
              </AlertDialogDescription>
            </AlertDialogHeader>
            {deleteError ? (
              <p role="alert" className="text-xs text-[var(--failed)]">
                {deleteError}
              </p>
            ) : null}
            <AlertDialogFooter>
              <AlertDialogCancel disabled={actions.deleting}>
                {t("ambient.cancel")}
              </AlertDialogCancel>
              <AlertDialogAction
                data-testid="thread-confirm-permanent-delete-btn"
                disabled={actions.deleteBlocked !== null}
                onClick={(event) => {
                  event.preventDefault();
                  void actions.deleteSession().then((err) => {
                    if (err) {
                      setDeleteError(err);
                    } else {
                      setDeleteOpen(false);
                    }
                  });
                }}
              >
                {actions.deleting ? t("sessionMenu.deleting") : t("sessionMenu.deleteConfirm")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
        {fresh.dialog}
      </div>
    </header>
  );
}
