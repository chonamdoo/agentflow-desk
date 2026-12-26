import {
  type AfRun,
  isSideChatSession,
  type Project,
  type Session,
  type Snapshot,
} from "@codeden/contracts";
import type { DraggableAttributes, DraggableSyntheticListeners } from "@dnd-kit/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  Archive,
  ChevronDown,
  ChevronRight,
  Folder,
  GripVertical,
  Plus,
  Trash2,
} from "lucide-react";
import { type CSSProperties, memo, useCallback, useRef, useState } from "react";
import { toast } from "sonner";
import { resolveAuthoritativeCardState } from "@/components/af/af-run-truth";
import { StatusDot } from "@/components/common/status-dot";
import { DeleteSessionDialog } from "@/components/thread/delete-session-dialog";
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
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { statusTone } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { useSessionActions } from "@/lib/session-actions";
import { withArchivedSession } from "@/lib/snapshot-reducer";
import { cn } from "@/lib/utils";
import { describeWorktreePreservationReason } from "@/lib/worktree-preservation";
import { useLayoutStore } from "@/stores/layout";
import {
  ArchiveOpenWorkList,
  fetchOpenWorkTasksForSession,
  isWorkTasksNotStoppedError,
} from "./archive-open-work-list";
import { ArchiveProjectDialog } from "./archive-project-dialog";
import { rowActive, rowBase, useIsActive } from "./nav-row";
import { ProjectAutomations } from "./project-automations";
import { type GroupPosition, useProjectMenu } from "./project-menu";
import { RowMenu, RowMenuButton, useRowMenu } from "./row-menu";
import { sessionMenuEntries } from "./session-menu";
import {
  countWaiting,
  useOpenConflicts,
  usePendingToolApprovals,
  withToolApprovals,
} from "./sidebar-bots";

const COMPACT_PROJECT_LIMIT = 4;

type SidebarTaskTone = "running" | "needs" | "done" | "failed" | "idle";

export type SidebarTaskItem =
  | {
      kind: "session";
      id: string;
      sessionId: string;
      projectId: string;
      title: string;
      tooltip: string;
      tone: SidebarTaskTone;
      priority: number;
      updatedAtMs: number;
      href: string;
      session?: Session;
    }
  | {
      kind: "card";
      id: string;
      projectId: string;
      title: string;
      tooltip: string;
      tone: SidebarTaskTone;
      priority: number;
      updatedAtMs: number;
      href: string;
    };

const SESSION_STATUS_PRIORITY: Record<Session["status"], number> = {
  waiting: 0,
  interrupted: 0,
  running: 1,
  starting: 1,
  failed: 2,
  queued: 3,
  created: 3,
  completed: 4,
  idle: 4,
  stopped: 4,
};

function sessionTaskTone(status: Session["status"]): SidebarTaskTone {
  const tone = statusTone[status];
  if (tone === "waiting") return "needs";
  return tone;
}

function cardTaskMeta(cardState: string): { tone: SidebarTaskTone; priority: number } {
  switch (cardState) {
    case "NEEDS_YOU":
      return { tone: "needs", priority: 0 };
    case "WORKING":
    case "PR_OPEN":
      return { tone: "running", priority: 1 };
    case "BLOCKED":
    case "FAILED":
      return { tone: "failed", priority: 2 };
    case "READY_TO_MERGE":
    case "MERGED":
    case "DONE":
      return { tone: "done", priority: 4 };
    default:
      return { tone: "idle", priority: 4 };
  }
}

function parseTimestampMs(iso: string): number {
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : 0;
}

function buildChildTasks(
  projectId: string,
  agents: readonly Session[],
  runs: ReadonlyMap<string, AfRun>,
  afCards: ReadonlyArray<{
    key: string;
    origin?: string | null;
    title?: string | null;
    run?: string | null;
    card_state: string;
  }>,
): SidebarTaskItem[] {
  const attachedRuns = new Set<string>();
  const items: SidebarTaskItem[] = [];

  for (const session of agents) {
    if (session.af_run) attachedRuns.add(session.af_run);
    const linked =
      session.af_run && session.status === "completed"
        ? cardTaskMeta(
            resolveAuthoritativeCardState(
              { card_state: "DONE", run: session.af_run },
              runs.get(session.af_run),
            ).displayState,
          )
        : null;
    const title = session.title?.trim() || session.purpose;
    items.push({
      kind: "session",
      id: session.id,
      sessionId: session.id,
      projectId,
      title,
      tooltip: session.progress?.text ?? title,
      tone: linked?.tone ?? sessionTaskTone(session.status),
      priority: linked?.priority ?? SESSION_STATUS_PRIORITY[session.status],
      updatedAtMs: parseTimestampMs(session.updatedAt),
      href: `/sessions/${session.id}`,
      session,
    });
  }

  for (const card of afCards) {
    if (card.run && attachedRuns.has(card.run)) continue;
    const meta = cardTaskMeta(card.card_state);
    const title = card.title?.trim() || card.origin?.trim() || card.key;
    items.push({
      kind: "card",
      id: card.key,
      projectId,
      title,
      tooltip: title,
      tone: meta.tone,
      priority: meta.priority,
      updatedAtMs: 0,
      href: `/projects/${projectId}`,
    });
  }

  return items.sort((a, b) => a.priority - b.priority || b.updatedAtMs - a.updatedAtMs);
}

function SessionTaskMenuRow({
  session,
  task,
  rowClassName,
  active,
  settled,
  onRequestArchive,
}: {
  session: Session;
  task: Extract<SidebarTaskItem, { kind: "session" }>;
  rowClassName: string;
  active: boolean;
  settled: boolean;
  onRequestArchive: () => void;
}) {
  const { t } = useI18n();
  const actions = useSessionActions(session);
  const menu = useRowMenu();
  const [renaming, setRenaming] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const renameDoneRef = useRef(false);
  const renameFocusedRef = useRef(false);
  const rowRef = useRef<HTMLDivElement>(null);
  const entries = sessionMenuEntries(
    actions,
    () => {
      renameDoneRef.current = false;
      renameFocusedRef.current = false;
      setRenaming(true);
    },
    () => setDeleteOpen(true),
  );

  const finishRename = (next: string | null, byKey: boolean) => {
    if (renameDoneRef.current) return;
    renameDoneRef.current = true;
    setRenaming(false);
    const trimmed = next?.trim() ?? "";
    if (next !== null && trimmed.length > 0 && trimmed !== task.title) {
      actions.rename(trimmed);
    }
    if (byKey) {
      requestAnimationFrame(() => rowRef.current?.querySelector("a")?.focus());
    }
  };

  const content = (
    <div
      ref={rowRef}
      data-session-id={session.id}
      data-sidebar-row=""
      data-active={active ? "true" : undefined}
      className={cn(rowClassName, "group/task gap-1 pr-1")}
    >
      {renaming ? (
        <div className="flex min-w-0 flex-1 items-center gap-[var(--shell-child-gap)]">
          <StatusDot tone={task.tone} />
          <input
            type="text"
            ref={(el) => {
              if (el && !renameFocusedRef.current) {
                renameFocusedRef.current = true;
                el.focus();
                el.select();
              }
            }}
            defaultValue={task.title}
            maxLength={200}
            aria-label="Session title"
            data-testid={`sidebar-project-task-rename-input-${task.sessionId}`}
            className="h-7 min-w-0 flex-1 rounded-sm border border-[var(--line,var(--input))] bg-[var(--bg,var(--background))] px-[var(--s1_5u)] text-[length:var(--t-ui)] text-[var(--fg,var(--foreground))] outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:h-11 touch:h-11"
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter") finishRename(e.currentTarget.value, true);
              if (e.key === "Escape") finishRename(null, true);
            }}
            onBlur={(e) => finishRename(e.currentTarget.value, false)}
          />
        </div>
      ) : (
        <>
          <Link
            to="/sessions/$sessionId"
            params={{ sessionId: task.sessionId }}
            title={task.tooltip}
            data-testid={`sidebar-project-task-${task.id}`}
            data-active={active ? "true" : undefined}
            className="flex min-w-0 flex-1 items-center gap-[var(--shell-child-gap)] self-stretch rounded-[var(--r-md)] outline-none"
          >
            <StatusDot tone={task.tone} />
            <span
              className={cn(
                "min-w-0 flex-1 truncate",
                settled && !active && "text-sidebar-foreground/60",
              )}
            >
              {task.title}
            </span>
          </Link>
          <RowMenuButton
            menu={menu}
            entries={entries}
            label={`${task.title} actions`}
            className="size-5 opacity-0 transition-opacity group-focus-within/task:opacity-100 group-hover/task:opacity-100 data-[state=open]:opacity-100 pointer-coarse:size-11 pointer-coarse:opacity-100 touch:size-11 touch:opacity-100"
          />
          <button
            type="button"
            data-testid={`sidebar-project-task-delete-${task.sessionId}`}
            aria-label={t("sidebar.archiveChatNamed", { title: task.title })}
            title={t("sidebar.archiveChat")}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onRequestArchive();
            }}
            className="flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground opacity-0 transition-opacity group-hover/task:opacity-100 hover:bg-[var(--s3,var(--accent))] hover:text-foreground focus-visible:opacity-100 focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:size-11 pointer-coarse:opacity-100 touch:size-11 touch:opacity-100"
          >
            <Archive className="size-3" />
          </button>
        </>
      )}
    </div>
  );

  return (
    <>
      <RowMenu menu={menu} entries={entries}>
        {content}
      </RowMenu>
      {deleteOpen ? (
        <DeleteSessionDialog
          session={session}
          title={task.title}
          actions={actions}
          onClose={() => setDeleteOpen(false)}
        />
      ) : null}
    </>
  );
}

export function ChildTaskRow({ task }: { task: SidebarTaskItem }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const active = useIsActive(task.href, true);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notStoppedCount, setNotStoppedCount] = useState<number | null>(null);
  const capabilities = useCapabilities();
  const workTasksAvailable = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const snapshotSessions = useSnapshotData((s) => s.sessions, []);
  const sessionIdForHook = task.kind === "session" ? task.sessionId : "";
  const resolvedSessionForHook =
    task.kind === "session"
      ? (task.session ?? snapshotSessions.find((item) => item.id === sessionIdForHook))
      : undefined;
  const workTaskParentId =
    resolvedSessionForHook &&
    resolvedSessionForHook.role !== "pm" &&
    "parentSessionId" in resolvedSessionForHook &&
    typeof resolvedSessionForHook.parentSessionId === "string" &&
    resolvedSessionForHook.parentSessionId.length > 0
      ? resolvedSessionForHook.parentSessionId
      : null;
  const targetWorkSessionId = workTaskParentId ?? sessionIdForHook;
  const openTasksQuery = useQuery({
    queryKey: ["session-open-work-tasks", sessionIdForHook, targetWorkSessionId],
    queryFn: () =>
      fetchOpenWorkTasksForSession(
        client,
        targetWorkSessionId,
        Boolean(
          workTaskParentId &&
            snapshotSessions.find((item) => item.id === workTaskParentId)?.archivedAt,
        ),
      ),
    enabled: task.kind === "session" && confirming && workTasksAvailable,
    staleTime: 0,
  });
  const settled = task.tone === "done" || task.tone === "idle";
  const rowClassName = cn(
    rowBase,
    "min-h-9 shrink-0 gap-[var(--shell-child-gap)] rounded-[var(--r-sm)] pr-[var(--s2u)] pl-[calc(var(--s4u)-var(--shell-stroke))] text-[length:var(--t-ui)] leading-[var(--lh-ui)]",
    active && rowActive,
  );

  if (task.kind === "session") {
    const { sessionId, projectId } = task;
    const resolvedSession = resolvedSessionForHook;
    const allOpenTasks = openTasksQuery.data ?? [];
    const openWorkTasks = workTaskParentId
      ? allOpenTasks.filter((t) => t.sessionId === sessionId)
      : allOpenTasks;
    const hasOpenWorkTasks = openWorkTasks.length > 0 || notStoppedCount !== null;
    async function handleArchive(workTasks?: "stop") {
      if (busy) return;
      setBusy(true);
      try {
        const archived = await client.archiveSession(
          sessionId,
          workTasks ? { force: false, workTasks } : { force: false },
        );
        const archivedAt = archived?.session?.archivedAt ?? new Date().toISOString();
        queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
          s
            ? withArchivedSession(
                s,
                sessionId,
                archived?.session ? { ...archived.session, archivedAt } : { archivedAt },
              )
            : s,
        );
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
        setNotStoppedCount(null);
        setConfirming(false);
        const { worktree } = archived;
        const kept =
          worktree.status === "skipped_external" || worktree.status === "kept_changes"
            ? describeWorktreePreservationReason(worktree.status, worktree.reason, t)
            : undefined;
        const detail = worktree.message?.trim();
        let description = kept;
        if (kept && detail && !worktree.reason) description = detail;
        const unnamed =
          worktree.reason === "unsafe_worktree" || worktree.reason === "unapproved_repository";
        if (kept && detail && unnamed) {
          description = `${kept} ${detail}`;
        }
        toast.success(t("sidebar.archiveChatDone"), {
          description,
          action: {
            label: t("sidebar.openArchive"),
            onClick: () =>
              void navigate({
                to: "/projects/$projectId",
                params: { projectId },
                search: { tab: "work", archived: true },
              }),
          },
        });
        if (active) {
          void navigate({ to: "/projects/$projectId", params: { projectId } });
        }
      } catch (error) {
        const notStopped = isWorkTasksNotStoppedError(error);
        if (notStopped.matched) {
          setNotStoppedCount(notStopped.openCount ?? 0);
          return;
        }
        toast.error(t("sidebar.archiveChatFailed"), {
          description: error instanceof Error ? error.message : String(error),
        });
        setNotStoppedCount(null);
        setConfirming(false);
      } finally {
        setBusy(false);
      }
    }

    return (
      <>
        {resolvedSession ? (
          <SessionTaskMenuRow
            key={resolvedSession.id}
            session={resolvedSession}
            task={task}
            rowClassName={rowClassName}
            active={active}
            settled={settled}
            onRequestArchive={() => setConfirming(true)}
          />
        ) : (
          <div
            data-sidebar-row=""
            data-active={active ? "true" : undefined}
            className={cn(rowClassName, "group/task gap-1 pr-1")}
          >
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: task.sessionId }}
              title={task.tooltip}
              data-testid={`sidebar-project-task-${task.id}`}
              data-active={active ? "true" : undefined}
              className="flex min-w-0 flex-1 items-center gap-[var(--shell-child-gap)] self-stretch rounded-[var(--r-md)] outline-none"
            >
              <StatusDot tone={task.tone} />
              <span
                className={cn(
                  "min-w-0 flex-1 truncate",
                  settled && !active && "text-sidebar-foreground/60",
                )}
              >
                {task.title}
              </span>
            </Link>
            <button
              type="button"
              data-testid={`sidebar-project-task-delete-${task.sessionId}`}
              aria-label={t("sidebar.archiveChatNamed", { title: task.title })}
              title={t("sidebar.archiveChat")}
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                setConfirming(true);
              }}
              className="flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground opacity-0 transition-opacity group-hover/task:opacity-100 hover:bg-[var(--s3,var(--accent))] hover:text-foreground focus-visible:opacity-100 focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:size-11 pointer-coarse:opacity-100 touch:size-11 touch:opacity-100"
            >
              <Archive className="size-3" />
            </button>
          </div>
        )}
        <AlertDialog
          open={confirming}
          onOpenChange={(nextOpen) => {
            if (!busy) {
              if (!nextOpen) setNotStoppedCount(null);
              setConfirming(nextOpen);
            }
          }}
        >
          <AlertDialogContent data-testid={`delete-task-dialog-${task.sessionId}`}>
            <AlertDialogHeader>
              <AlertDialogTitle>{t("sidebar.archiveChat")}</AlertDialogTitle>
              <AlertDialogDescription>
                <strong className="line-clamp-2 wrap-anywhere font-semibold text-foreground">
                  {task.title}
                </strong>
                {t("sidebar.archiveChatBody")}
              </AlertDialogDescription>
            </AlertDialogHeader>
            {hasOpenWorkTasks && (
              <ArchiveOpenWorkList
                tasks={openWorkTasks}
                notStoppedCount={notStoppedCount}
                testId="archive-session-open-work-list"
              />
            )}
            <AlertDialogFooter>
              <AlertDialogCancel disabled={busy}>{t("project.modeCancel")}</AlertDialogCancel>
              {notStoppedCount !== null ? (
                <AlertDialogAction
                  data-testid="archive-retry-stop-btn"
                  disabled={busy}
                  onClick={(event) => {
                    event.preventDefault();
                    void handleArchive("stop");
                  }}
                >
                  다시 시도
                </AlertDialogAction>
              ) : hasOpenWorkTasks ? (
                <>
                  <AlertDialogAction
                    variant="outline"
                    data-testid="archive-keep-work-tasks-btn"
                    disabled={busy}
                    onClick={(event) => {
                      event.preventDefault();
                      void handleArchive();
                    }}
                  >
                    작업은 두고 보관하기
                  </AlertDialogAction>
                  <AlertDialogAction
                    data-testid="archive-stop-work-tasks-btn"
                    disabled={busy}
                    onClick={(event) => {
                      event.preventDefault();
                      void handleArchive("stop");
                    }}
                  >
                    작업을 멈추고 보관하기
                  </AlertDialogAction>
                </>
              ) : (
                <AlertDialogAction
                  data-testid="confirm-task-delete-btn"
                  disabled={busy}
                  onClick={(event) => {
                    event.preventDefault();
                    void handleArchive();
                  }}
                >
                  {t("sidebar.archiveChatConfirm")}
                </AlertDialogAction>
              )}
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </>
    );
  }

  return (
    <Link
      to="/projects/$projectId"
      params={{ projectId: task.projectId }}
      search={{ tab: "work" }}
      title={task.tooltip}
      data-sidebar-row=""
      data-testid={`sidebar-project-task-${task.id}`}
      data-active={active ? "true" : undefined}
      aria-current={active ? "page" : undefined}
      className={rowClassName}
    >
      <StatusDot tone={task.tone} />
      <span
        className={cn(
          "min-w-0 flex-1 truncate",
          settled && !active && "text-sidebar-foreground/60",
        )}
      >
        {task.title}
      </span>
    </Link>
  );
}

export function ProjectTile({ project, className }: { project: Project; className?: string }) {
  const hue = (project.slug.split("").reduce((h, c) => h + c.charCodeAt(0), 0) * 29) % 360;
  return (
    <span
      className={cn(
        "inline-flex size-4 shrink-0 items-center justify-center rounded-[5px] text-3xs font-bold uppercase",
        className,
      )}
      style={{ background: `oklch(0.7 0.11 ${hue} / 0.2)`, color: `oklch(0.75 0.13 ${hue})` }}
      aria-hidden
    >
      {project.name.charAt(0)}
    </span>
  );
}

export interface ProjectDrag {
  setNodeRef: (element: HTMLElement | null) => void;
  setActivatorNodeRef: (element: HTMLElement | null) => void;
  attributes: DraggableAttributes;
  listeners: DraggableSyntheticListeners;
  style: CSSProperties;
  isDragging: boolean;
}

interface ProjectGroupProps {
  project: Project;
  sessions: Session[];
  waitingCount?: number;
  drag?: ProjectDrag;
  position: GroupPosition;
  forceExpand?: boolean;
}

function sameProjectGroupProps(a: ProjectGroupProps, b: ProjectGroupProps): boolean {
  return (
    a.project === b.project &&
    a.sessions === b.sessions &&
    a.waitingCount === b.waitingCount &&
    a.position.index === b.position.index &&
    a.position.count === b.position.count &&
    Boolean(a.forceExpand) === Boolean(b.forceExpand) &&
    Boolean(a.drag) === Boolean(b.drag) &&
    a.drag?.isDragging === b.drag?.isDragging &&
    a.drag?.style.transform === b.drag?.style.transform &&
    a.drag?.style.transition === b.drag?.style.transition
  );
}

export const ProjectGroup = memo(function ProjectGroup({
  project,
  sessions,
  waitingCount: waitingCountProp,
  drag,
  position,
  forceExpand = false,
}: ProjectGroupProps) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const active = useIsActive(`/projects/${project.id}`, false);
  const menu = useRowMenu();
  const [archiving, setArchiving] = useState(false);
  const scrollTop = useRef(0);
  const restoreScroll = useCallback((list: HTMLDivElement | null) => {
    if (list) list.scrollTop = scrollTop.current;
  }, []);
  const storedExpanded = useLayoutStore((s) => s.expandedProjects[project.id]);
  const toggleProject = useLayoutStore((s) => s.toggleProject);
  const collapsed = forceExpand
    ? false
    : !(storedExpanded ?? position.count <= COMPACT_PROJECT_LIMIT);

  const afState = useSnapshotData((s) => s.af, undefined);
  const automationsEnabled = useSnapshotData((s) => s.features?.automations ?? false, false);
  const afProject = afState?.projects?.find((p) => p.id === project.id) ?? null;
  const projectHold = Boolean(afProject && (afProject as { hold?: unknown }).hold);
  const inbox = useSnapshotData((s) => s.inbox, []);
  const toolApprovals = usePendingToolApprovals().data ?? [];
  const conflicts = useOpenConflicts().data ?? [];

  const runs = new Map<string, AfRun>();
  for (const run of afProject?.runs ?? []) {
    if (!run.project || run.project === project.id) runs.set(run.run, run);
  }
  const afCards = (afProject?.cards ?? []).map((card) => ({
    ...card,
    card_state: resolveAuthoritativeCardState(card, card.run ? runs.get(card.run) : undefined)
      .displayState,
  }));
  const entries = useProjectMenu(project, position, () => setArchiving(true), {
    fixedOrder: !drag,
  });
  const agents = sessions.filter(
    (s) => s.role === "agent" && !s.archivedAt && !isSideChatSession(s),
  );
  const pmSessions = forceExpand ? sessions.filter((s) => s.role === "pm" && !s.archivedAt) : [];
  const childTasks = buildChildTasks(project.id, [...agents, ...pmSessions], runs, afCards);
  const hasChildTasks = childTasks.length > 0;
  const waitingSessions = agents.filter((s) => s.status === "waiting").length;
  const needsCardCount = afCards.filter((c) => c.card_state === "NEEDS_YOU").length;
  const waitingCount =
    waitingCountProp ??
    countWaiting(
      withToolApprovals(inbox, toolApprovals, sessions).filter(
        (item) => item.projectId === project.id,
      ),
      conflicts.filter((c) => c.projectId === project.id),
      0,
    );
  const needsCount = Math.max(waitingCount, needsCardCount, waitingSessions);
  const readyToMerge = afCards.some((c) => c.card_state === "READY_TO_MERGE");
  const workingCardCount = afCards.filter((c) => c.card_state === "WORKING").length;
  const runningSessions = agents.filter((s) => statusTone[s.status] === "running").length;
  const workingCount = Math.max(workingCardCount, runningSessions);

  const renderStatusPill = () => {
    if (projectHold) {
      return (
        <span
          data-testid="sidebar-project-status"
          data-project-id={project.id}
          data-status="hold"
          className="ml-auto shrink-0 rounded-full bg-[color-mix(in_oklch,var(--refusal,var(--muted-foreground))_15%,transparent)] px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap text-[var(--refusal,var(--muted-foreground))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--refusal,var(--muted-foreground))_30%,transparent)]"
        >
          ⏸ {t("nav.projectStatusHold")}
        </span>
      );
    }
    if (needsCount > 0) {
      return (
        <span
          data-testid="sidebar-project-inbox-badge"
          data-project-id={project.id}
          data-status="needs"
          className="ml-auto shrink-0 rounded-full bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_15%,transparent)] px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap text-[var(--needs,var(--status-waiting))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_30%,transparent)] tabular-nums"
        >
          ⚠ {t("nav.projectStatusNeeds", { count: needsCount })}
        </span>
      );
    }
    if (readyToMerge) {
      return (
        <span
          data-testid="sidebar-project-status"
          data-project-id={project.id}
          data-status="ready"
          className="ml-auto shrink-0 rounded-full bg-[color-mix(in_oklch,var(--done,var(--status-done))_15%,transparent)] px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap text-[var(--done,var(--status-done))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--done,var(--status-done))_30%,transparent)]"
        >
          ✓ {t("nav.projectStatusReady")}
        </span>
      );
    }
    if (workingCount > 0) {
      return (
        <span
          data-testid="sidebar-project-status"
          data-project-id={project.id}
          data-status="working"
          className="ml-auto shrink-0 rounded-full bg-[color-mix(in_oklch,var(--running,var(--status-running))_15%,transparent)] px-1.5 py-0.5 text-3xs font-semibold whitespace-nowrap text-[var(--running,var(--status-running))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--running,var(--status-running))_30%,transparent)] tabular-nums"
        >
          ● {t("nav.projectStatusWorking", { count: workingCount })}
        </span>
      );
    }
    return null;
  };

  const head = (
    <div
      {...drag?.listeners}
      data-sidebar-row=""
      data-active={active ? "true" : undefined}
      className={cn(
        rowBase,
        "group/head pr-[var(--s1u)] pointer-coarse:flex-wrap pointer-coarse:gap-0",
        active && rowActive,
      )}
    >
      {drag && (
        <button
          type="button"
          ref={drag.setActivatorNodeRef}
          {...drag.attributes}
          aria-label={`Reorder ${project.name}`}
          className="absolute top-1/2 -left-3 flex h-5 w-3 -translate-y-1/2 cursor-grab items-center justify-center rounded-sm text-muted-foreground/70 opacity-0 outline-none transition-opacity group-hover/head:opacity-100 hover:text-foreground focus-visible:opacity-100 focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] active:cursor-grabbing pointer-coarse:pointer-events-none pointer-coarse:not-focus-visible:sr-only pointer-coarse:focus-visible:left-0"
        >
          <GripVertical className="size-3" />
        </button>
      )}
      {hasChildTasks && (
        <button
          type="button"
          data-testid={`sidebar-project-toggle-${project.id}`}
          aria-expanded={!collapsed}
          aria-label={`${project.name} ${collapsed ? "작업 펼치기" : "작업 접기"}`}
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            toggleProject(project.id, collapsed);
          }}
          className="-ml-1 flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground outline-none transition-colors hover:bg-[var(--s3,var(--accent))] hover:text-foreground focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
        >
          {collapsed ? <ChevronRight className="size-3.5" /> : <ChevronDown className="size-3.5" />}
        </button>
      )}
      <Link
        to="/projects/$projectId"
        params={{ projectId: project.id }}
        className={cn(
          "flex min-w-0 flex-1 items-center gap-[var(--s2u)] text-left outline-none pointer-coarse:min-h-[var(--sz-control-lg)] pointer-coarse:basis-auto pointer-coarse:flex-wrap pointer-coarse:gap-[var(--s1u)]",
          hasChildTasks && "pointer-coarse:max-w-[calc(100%-var(--sz-control-lg))]",
        )}
      >
        <span className="flex min-w-0 flex-1 items-center gap-[var(--s2u)] pointer-coarse:basis-auto pointer-coarse:gap-[var(--s1u)]">
          <Folder className="size-[var(--sz-icon-md)] shrink-0" />
          <span className="min-w-0 flex-1 truncate font-medium" title={project.name}>
            {project.name}
          </span>
        </span>
        {renderStatusPill()}
      </Link>
      <div
        onPointerDown={(e) => e.stopPropagation()}
        className="pointer-events-none absolute top-1/2 right-[var(--s1u)] flex -translate-y-1/2 items-center gap-[var(--s0_5u)] rounded-[var(--r-md)] bg-[var(--s2,var(--sidebar-accent))] pl-[var(--s1u)] opacity-0 transition-opacity group-hover/head:pointer-events-auto group-hover/head:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100 has-[[data-state=open]]:pointer-events-auto has-[[data-state=open]]:opacity-100 pointer-coarse:static pointer-coarse:pointer-events-auto pointer-coarse:ml-auto pointer-coarse:shrink-0 pointer-coarse:translate-y-0 pointer-coarse:bg-transparent pointer-coarse:opacity-100 touch:pointer-events-auto touch:opacity-100"
      >
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          data-testid={`sidebar-project-new-task-${project.id}`}
          title={t("project.newSession")}
          aria-label={`${project.name} ${t("project.newSession")}`}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            toggleProject(project.id, true);
            void navigate({ to: "/projects/$projectId/new", params: { projectId: project.id } });
          }}
          className="text-muted-foreground hover:bg-[var(--s3)] hover:text-foreground"
        >
          <Plus className="size-[var(--s3_5u)]" />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          data-testid={`sidebar-project-delete-${project.id}`}
          title="프로젝트 삭제"
          aria-label={`${project.name} 삭제`}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            setArchiving(true);
          }}
          className="text-muted-foreground hover:bg-destructive/15 hover:text-destructive"
        >
          <Trash2 className="size-[var(--s3_5u)]" />
        </Button>
        {entries.length > 0 && (
          <RowMenuButton
            menu={menu}
            entries={entries}
            label={`${project.name} actions`}
            className="pointer-coarse:size-[var(--sz-control-lg)] touch:size-[var(--sz-control-lg)]"
          />
        )}
      </div>
    </div>
  );

  return (
    <div
      ref={drag?.setNodeRef}
      style={drag?.style}
      data-project-id={project.id}
      className={cn(
        "flex flex-col",
        drag?.isDragging &&
          "relative z-10 rounded-md bg-sidebar shadow-md ring-1 ring-sidebar-border",
      )}
    >
      {entries.length > 0 ? (
        <RowMenu menu={menu} entries={entries}>
          {head}
        </RowMenu>
      ) : (
        head
      )}
      {hasChildTasks && !collapsed && (
        <div
          ref={restoreScroll}
          data-testid={`sidebar-project-tasks-${project.id}`}
          onScroll={(event) => {
            scrollTop.current = event.currentTarget.scrollTop;
          }}
          className="scroll-thin mt-[var(--shell-inset)] mr-[var(--shell-inset)] mb-[calc(var(--s2u)-var(--shell-stroke))] ml-3 flex max-h-[180px] flex-col overflow-y-auto border-l border-line pr-[var(--shell-inset)] pl-[var(--shell-child-gap)]"
        >
          {childTasks.map((task) => (
            <ChildTaskRow key={task.id} task={task} />
          ))}
        </div>
      )}
      {automationsEnabled && <ProjectAutomations projectId={project.id} />}
      <ArchiveProjectDialog
        project={project}
        sessions={sessions}
        isAfProject={Boolean(afProject)}
        open={archiving}
        onOpenChange={setArchiving}
      />
    </div>
  );
}, sameProjectGroupProps);
