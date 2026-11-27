import { isSideChatSession, type Project, type Session } from "@codeden/contracts";
import type { DraggableAttributes, DraggableSyntheticListeners } from "@dnd-kit/core";
import { Link, useNavigate } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, GripVertical, Plus } from "lucide-react";
import { type CSSProperties, useState } from "react";
import { StatusDot } from "@/components/common/status-dot";
import { statusTone } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { ArchiveProjectDialog } from "./archive-project-dialog";
import { rowActive, rowBase, useIsActive } from "./nav-row";
import { ProjectAutomations } from "./project-automations";
import { type GroupPosition, useProjectMenu } from "./project-menu";
import { RowMenu, RowMenuButton, useRowMenu } from "./row-menu";

const NON_ACTIONABLE_INBOX_KINDS = new Set(["message", "automation_result"]);
const INITIAL_VISIBLE_TASKS = 5;

type SidebarTaskTone = "running" | "needs" | "done" | "failed" | "idle";

type SidebarTaskItem =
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
    const title = session.title?.trim() || session.purpose;
    items.push({
      kind: "session",
      id: session.id,
      sessionId: session.id,
      projectId,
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

function ChildTaskRow({ task }: { task: SidebarTaskItem }) {
  const active = useIsActive(task.href, true);
  const settled = task.tone === "done" || task.tone === "idle";
  const rowClassName = cn(rowBase, "h-7 gap-2 px-2 text-xs", active && rowActive);

  if (task.kind === "session") {
    return (
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: task.sessionId }}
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
  const entries = useProjectMenu(
    project,
    position,
    afProject ? undefined : () => setArchiving(true),
  );
  const agents = sessions.filter(
    (s) => s.role === "agent" && !s.archivedAt && !isSideChatSession(s),
  );
  const childTasks = buildChildTasks(project.id, agents, afCards);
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
        {drag && <RowMenuButton menu={menu} entries={entries} label={`${project.name} actions`} />}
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
      {drag ? (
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
          {visibleTasks.map((task) => (
            <ChildTaskRow key={task.id} task={task} />
          ))}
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
      {automationsEnabled && <ProjectAutomations projectId={project.id} />}
      {!afProject && (
        <ArchiveProjectDialog
          project={project}
          sessions={sessions}
          open={archiving}
          onOpenChange={setArchiving}
        />
      )}
    </div>
  );
}
