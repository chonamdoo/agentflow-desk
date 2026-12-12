import { isSideChatSession, type Project, type Session, type Snapshot } from "@codeden/contracts";
import type { DraggableAttributes, DraggableSyntheticListeners } from "@dnd-kit/core";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, GripVertical, Plus, Trash2 } from "lucide-react";
import { type CSSProperties, useState } from "react";
import { toast } from "sonner";
import { StatusDot } from "@/components/common/status-dot";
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
import { ApiRequestError, useClient } from "@/lib/api";
import { statusTone } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { withArchivedSession } from "@/lib/snapshot-reducer";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { ArchiveProjectDialog } from "./archive-project-dialog";
import { rowActive, rowBase, useIsActive } from "./nav-row";
import { ProjectAutomations } from "./project-automations";
import { type GroupPosition, useProjectMenu } from "./project-menu";
import { RowMenu, RowMenuButton, useRowMenu } from "./row-menu";
import { SessionRow } from "./session-row";

const NON_ACTIONABLE_INBOX_KINDS = new Set(["message", "automation_result"]);
const INITIAL_VISIBLE_TASKS = 5;

type SidebarTaskTone = "running" | "needs" | "done" | "failed" | "idle";

export type SidebarTaskItem =
  | {
      kind: "session";
      id: string;
      sessionId: string;
      projectId: string;
      role: Session["role"];
      title: string;
      tooltip: string;
      tone: SidebarTaskTone;
      priority: number;
      updatedAtMs: number;
      href: string;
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

type ProjectTask =
  | (Extract<SidebarTaskItem, { kind: "session" }> & { session: Session })
  | Extract<SidebarTaskItem, { kind: "card" }>;

function buildChildTasks(
  projectId: string,
  agents: readonly Session[],
  afCards: ReadonlyArray<{
    key: string;
    origin?: string | null;
    title?: string | null;
    run?: string | null;
    card_state: string;
  }>,
): ProjectTask[] {
  const attachedRuns = new Set<string>();
  const items: ProjectTask[] = [];

  for (const session of agents) {
    if (session.af_run) attachedRuns.add(session.af_run);
    const title = session.title?.trim() || session.purpose;
    items.push({
      kind: "session",
      session,
      id: session.id,
      sessionId: session.id,
      projectId,
      role: session.role,
      title,
      tooltip: session.progress?.text ?? title,
      tone: sessionTaskTone(session.status),
      priority: SESSION_STATUS_PRIORITY[session.status],
      updatedAtMs: parseTimestampMs(session.updatedAt),
      href: `/sessions/${session.id}`,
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

function errorCodeOf(error: unknown): string | undefined {
  if (error instanceof ApiRequestError) return error.code;
  if (typeof error === "object" && error !== null && "code" in error) {
    const code = (error as { code?: unknown }).code;
    return typeof code === "string" ? code : undefined;
  }
  return undefined;
}

export function ChildTaskRow({ task }: { task: SidebarTaskItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const active = useIsActive(task.href, true);
  const [confirming, setConfirming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const settled = task.tone === "done" || task.tone === "idle";
  const rowClassName = cn(rowBase, "h-7 gap-2 px-2 text-xs", active && rowActive);

  if (task.kind === "session") {
    const { sessionId, projectId, role } = task;
    async function handleDelete() {
      if (deleting) return;
      setDeleting(true);
      try {
        if (role === "pm") {
          const fresh = await client.orchestration.startFresh("pm", projectId, sessionId);
          const archivedId = fresh.archivedSessionId ?? sessionId;
          const archivedAt = new Date().toISOString();
          queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
            if (!s) return s;
            const archivedSnap = withArchivedSession(s, archivedId, { archivedAt });
            const sessions = archivedSnap.sessions.some((item) => item.id === fresh.session.id)
              ? archivedSnap.sessions
              : [...archivedSnap.sessions, fresh.session];
            return {
              ...archivedSnap,
              sessions,
              roleSessions: {
                orchestrator: archivedSnap.roleSessions?.orchestrator ?? null,
                pms: { ...(archivedSnap.roleSessions?.pms ?? {}), [projectId]: fresh.session.id },
              },
            };
          });
          void queryClient.invalidateQueries({ queryKey: snapshotKey });
          setConfirming(false);
          toast.success("새 대화가 시작되었습니다");
          if (active) {
            void navigate({ to: "/projects/$projectId", params: { projectId } });
          }
          return;
        }
        await client.archiveSession(sessionId, { force: false });
        const archivedAt = new Date().toISOString();
        queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
          s ? withArchivedSession(s, sessionId, { archivedAt }) : s,
        );
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
        setConfirming(false);
        toast.success("대화가 삭제되었습니다");
        if (active) {
          void navigate({ to: "/projects/$projectId", params: { projectId } });
        }
      } catch (error) {
        const code = errorCodeOf(error);
        if (code === "turn_running") {
          toast.error("대화를 새로 시작할 수 없습니다", {
            description: "현재 대화가 진행 중입니다. 완료되거나 중지된 후 다시 시도하세요.",
          });
        } else if (code === "request_open") {
          toast.error("대화를 새로 시작할 수 없습니다", {
            description: "대기 중인 질문이나 승인 요청에 먼저 응답하세요.",
          });
        } else {
          toast.error("대화를 삭제하지 못했습니다", {
            description: error instanceof Error ? error.message : String(error),
          });
        }
        setConfirming(false);
      } finally {
        setDeleting(false);
      }
    }

    return (
      <div className={cn(rowBase, "group/task h-7 gap-1 pr-1 pl-2 text-xs", active && rowActive)}>
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: task.sessionId }}
          title={task.tooltip}
          data-testid={`sidebar-project-task-${task.id}`}
          data-active={active ? "true" : undefined}
          className="flex min-w-0 flex-1 items-center gap-2 pr-6 outline-none touch:pr-9"
        >
          <StatusDot tone={task.tone} />
          <span className={cn("min-w-0 flex-1 truncate", settled && "text-sidebar-foreground/60")}>
            {task.title}
          </span>
        </Link>
        <button
          type="button"
          data-testid={`sidebar-project-task-delete-${task.sessionId}`}
          aria-label={`${task.title} 삭제`}
          title="대화 삭제"
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            setConfirming(true);
          }}
          className="flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground opacity-0 transition-opacity group-hover/task:opacity-100 hover:bg-destructive/15 hover:text-destructive focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-sidebar-ring focus-visible:outline-none touch:opacity-100"
        >
          <Trash2 className="size-3" />
        </button>
        <AlertDialog
          open={confirming}
          onOpenChange={(nextOpen) => {
            if (!deleting) setConfirming(nextOpen);
          }}
        >
          <AlertDialogContent data-testid={`delete-task-dialog-${task.sessionId}`}>
            <AlertDialogHeader>
              <AlertDialogTitle>대화 삭제</AlertDialogTitle>
              <AlertDialogDescription>
                {role === "pm" ? (
                  <>
                    이 작업은{" "}
                    <strong className="font-semibold text-foreground">{task.title}</strong> 대화
                    기록을 비우고 새 대화를 시작합니다. 파일은 디스크에 그대로 남아 있습니다.
                  </>
                ) : (
                  <>
                    이 작업은{" "}
                    <strong className="font-semibold text-foreground">{task.title}</strong> 대화만
                    삭제합니다. 파일은 디스크에 그대로 남아 있습니다.
                  </>
                )}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel disabled={deleting}>취소</AlertDialogCancel>
              <AlertDialogAction
                variant="destructive"
                data-testid="confirm-task-delete-btn"
                disabled={deleting}
                onClick={(event) => {
                  event.preventDefault();
                  void handleDelete();
                }}
              >
                삭제
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
    );
  }

  return (
    <Link
      to="/projects/$projectId"
      params={{ projectId: task.projectId }}
      search={{ tab: "work" }}
      title={task.tooltip}
      data-testid={`sidebar-project-task-${task.id}`}
      data-active={active ? "true" : undefined}
      className={rowClassName}
    >
      <StatusDot tone={task.tone} />
      <span className={cn("min-w-0 flex-1 truncate", settled && "text-sidebar-foreground/60")}>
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

export function ProjectGroup({
  project,
  sessions,
  drag,
  position,
}: {
  project: Project;
  sessions: Session[];
  drag?: ProjectDrag;
  position: GroupPosition;
}) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const active = useIsActive(`/projects/${project.id}`, false);
  const menu = useRowMenu();
  const [archiving, setArchiving] = useState(false);
  const [showAllTasks, setShowAllTasks] = useState(false);
  const storedExpanded = useLayoutStore((s) => s.expandedProjects[project.id]);
  const toggleProject = useLayoutStore((s) => s.toggleProject);
  const collapsed = storedExpanded === false;

  const afState = useSnapshotData((s) => s.af, undefined);
  const automationsEnabled = useSnapshotData((s) => s.features?.automations ?? false, false);
  const afProject = afState?.projects?.find((p) => p.id === project.id) ?? null;
  const projectHold = Boolean(afProject && (afProject as { hold?: unknown }).hold);
  const actionableInbox = useSnapshotData(
    (s) =>
      s.inbox.filter(
        (item) =>
          item.status === "open" &&
          item.projectId === project.id &&
          !NON_ACTIONABLE_INBOX_KINDS.has(item.kind),
      ),
    [],
  );

  const afCards = afProject?.cards ?? [];
  const entries = useProjectMenu(project, position, () => setArchiving(true), {
    fixedOrder: !drag,
  });
  const agents = sessions.filter(
    (s) => s.role === "agent" && !s.archivedAt && !isSideChatSession(s),
  );
  const childTasks = buildChildTasks(project.id, agents, afCards);
  const archivedCount = sessions.reduce(
    (count, session) => count + (session.archivedAt && !isSideChatSession(session) ? 1 : 0),
    0,
  );
  const hasChildTasks = childTasks.length > 0;
  const hiddenTaskCount = Math.max(0, childTasks.length - INITIAL_VISIBLE_TASKS);
  const visibleTasks = showAllTasks ? childTasks : childTasks.slice(0, INITIAL_VISIBLE_TASKS);
  const waitingSessions = agents.filter((s) => s.status === "waiting").length;
  const needsCardCount = afCards.filter((c) => c.card_state === "NEEDS_YOU").length;
  const needsCount = Math.max(actionableInbox.length, needsCardCount, waitingSessions);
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
    <div {...drag?.listeners} className={cn(rowBase, "group/head pr-1", active && rowActive)}>
      {drag && (
        <button
          type="button"
          ref={drag.setActivatorNodeRef}
          {...drag.attributes}
          aria-label={`Reorder ${project.name}`}
          className="absolute top-1/2 -left-3 flex h-5 w-3 -translate-y-1/2 cursor-grab items-center justify-center rounded-sm text-muted-foreground/70 opacity-0 outline-none transition-opacity group-hover/head:opacity-100 hover:text-foreground focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-sidebar-ring active:cursor-grabbing"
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
          className="-ml-1 flex size-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground transition-colors hover:bg-[var(--s3,var(--accent))] hover:text-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring focus-visible:outline-none"
        >
          {collapsed ? <ChevronRight className="size-3.5" /> : <ChevronDown className="size-3.5" />}
        </button>
      )}
      <Link
        to="/projects/$projectId"
        params={{ projectId: project.id }}
        className="flex min-w-0 flex-1 items-center gap-2 text-left outline-none"
      >
        <ProjectTile project={project} />
        <span className="min-w-0 flex-1 truncate font-medium" title={project.name}>
          {project.name}
        </span>
        {renderStatusPill()}
      </Link>
      <div
        onPointerDown={(e) => e.stopPropagation()}
        className="pointer-events-none absolute top-1/2 right-1 flex -translate-y-1/2 items-center gap-0.5 rounded-md bg-[var(--s2,var(--sidebar-accent))] pl-1 opacity-0 transition-opacity group-hover/head:pointer-events-auto group-hover/head:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100 has-[[data-state=open]]:pointer-events-auto has-[[data-state=open]]:opacity-100 touch:pointer-events-auto touch:opacity-100"
      >
        <button
          type="button"
          data-testid={`sidebar-project-new-task-${project.id}`}
          title={t("project.newSession")}
          aria-label={`${project.name} ${t("project.newSession")}`}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            toggleProject(project.id, true);
            void navigate({ to: "/projects/$projectId/new", params: { projectId: project.id } });
          }}
          className="flex size-6 items-center justify-center rounded-sm text-muted-foreground transition-colors hover:bg-[var(--s3,var(--accent))] hover:text-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring focus-visible:outline-none"
        >
          <Plus className="size-3.5" />
        </button>
        <button
          type="button"
          data-testid={`sidebar-project-delete-${project.id}`}
          title="프로젝트 삭제"
          aria-label={`${project.name} 삭제`}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            setArchiving(true);
          }}
          className="flex size-6 items-center justify-center rounded-sm text-muted-foreground transition-colors hover:bg-destructive/15 hover:text-destructive focus-visible:ring-2 focus-visible:ring-sidebar-ring focus-visible:outline-none"
        >
          <Trash2 className="size-3.5" />
        </button>
        {entries.length > 0 && (
          <RowMenuButton menu={menu} entries={entries} label={`${project.name} actions`} />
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
          data-testid={`sidebar-project-tasks-${project.id}`}
          className="mt-0.5 ml-3 flex flex-col gap-0.5 border-l border-line pl-2"
        >
          {visibleTasks.map((task) =>
            task.kind === "session" ? (
              <SessionRow key={task.id} session={task.session}>
                <ChildTaskRow task={task} />
              </SessionRow>
            ) : (
              <ChildTaskRow key={task.id} task={task} />
            ),
          )}
          {hiddenTaskCount > 0 && (
            <button
              type="button"
              data-testid={`sidebar-project-tasks-more-${project.id}`}
              onClick={() => setShowAllTasks((prev) => !prev)}
              className="flex h-6 w-full items-center rounded-sm px-2 text-left text-3xs font-medium text-muted-foreground transition-colors hover:bg-[var(--s2,var(--sidebar-accent))]/75 hover:text-foreground focus-visible:ring-2 focus-visible:ring-sidebar-ring focus-visible:outline-none"
            >
              {showAllTasks ? "접기" : `더 보기 (+${hiddenTaskCount})`}
            </button>
          )}
        </div>
      )}
      {!collapsed && archivedCount > 0 && (
        <Link
          to="/projects/$projectId"
          params={{ projectId: project.id }}
          search={{ tab: "work", archived: true }}
          className={cn(rowBase, "ml-3 px-2 text-xs text-muted-foreground")}
        >
          {t("project.archivedCount", { count: archivedCount })}
        </Link>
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
}
