import type { InboxItem, Project, Session, SessionToolApprovalRecord } from "@codeden/contracts";
import {
  type Announcements,
  closestCenter,
  DndContext,
  type DragEndEvent,
  KeyboardSensor,
  type Modifier,
  PointerSensor,
  type UniqueIdentifier,
  useSensor,
  useSensors,
} from "@dnd-kit/core";
import {
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { useMemo } from "react";
import { useProjectActions } from "@/lib/project-actions";
import { useSnapshotData } from "@/lib/queries";
import { ProjectGroup } from "./project-group";
import type { GroupPosition } from "./project-menu";
import {
  countWaiting,
  useOpenConflicts,
  usePendingToolApprovals,
  withToolApprovals,
} from "./sidebar-bots";

const NO_SESSIONS: Session[] = [];
const NO_INBOX: InboxItem[] = [];
const NO_APPROVALS: readonly SessionToolApprovalRecord[] = [];
const NO_CONFLICTS: readonly { readonly id: string; readonly projectId: string | null }[] = [];

function groupByProject<T extends { readonly projectId: string | null }>(
  items: readonly T[],
): Map<string, T[]> {
  const map = new Map<string, T[]>();
  for (const item of items) {
    if (!item.projectId) continue;
    const list = map.get(item.projectId);
    if (list) list.push(item);
    else map.set(item.projectId, [item]);
  }
  return map;
}

/** Drags move up and down only. */
const verticalOnly: Modifier = ({ transform }) => ({ ...transform, x: 0 });

const screenReaderInstructions = {
  draggable:
    "To reorder, press space or enter, move with the up and down arrow keys, then press space or enter to drop, or escape to cancel.",
};

function SortableProject({
  project,
  sessions,
  hiddenSessionIds,
  waitingCount,
  position,
  fixedOrder,
  forceExpand,
  inDrawer,
}: {
  project: Project;
  sessions: Session[];
  hiddenSessionIds?: ReadonlySet<string>;
  waitingCount: number;
  position: GroupPosition;
  fixedOrder: boolean;
  forceExpand?: boolean;
  inDrawer?: boolean;
}) {
  const sortable = useSortable({ id: project.id, disabled: fixedOrder });
  const drag = {
    setNodeRef: sortable.setNodeRef,
    setActivatorNodeRef: sortable.setActivatorNodeRef,
    attributes: sortable.attributes,
    listeners: sortable.listeners,
    style: {
      transform: CSS.Translate.toString(sortable.transform),
      transition: sortable.transition,
    },
    isDragging: sortable.isDragging,
  };
  return (
    <ProjectGroup
      project={project}
      sessions={sessions}
      hiddenSessionIds={hiddenSessionIds}
      waitingCount={waitingCount}
      drag={fixedOrder ? undefined : drag}
      position={position}
      forceExpand={forceExpand}
      inDrawer={inDrawer}
    />
  );
}

/**
 * One group of the project list (pinned, or the rest), sortable on its own: projects never
 * cross groups by dragging. Mouse drags start after 6px so clicks still open and expand; the
 * grip in each row's gutter starts a keyboard move.
 */
export function SortableProjectGroup({
  projects,
  sessions,
  hiddenSessionIds,
  label,
  fixedOrder = false,
  visible,
  forceExpand = false,
  inDrawer = false,
}: {
  projects: Project[];
  visible?: (project: Project, index: number) => boolean;
  sessions: Session[];
  hiddenSessionIds?: ReadonlySet<string>;
  /** Group name for screen reader announcements. */
  label: string;
  fixedOrder?: boolean;
  forceExpand?: boolean;
  inDrawer?: boolean;
}) {
  const actions = useProjectActions();
  const inbox = useSnapshotData((s) => s.inbox, NO_INBOX);
  const toolApprovals = usePendingToolApprovals().data ?? NO_APPROVALS;
  const conflicts = useOpenConflicts().data ?? NO_CONFLICTS;
  const sessionsByProject = useMemo(() => groupByProject(sessions), [sessions]);
  const waitingCountByProject = useMemo(() => {
    const itemsByProject = groupByProject(withToolApprovals(inbox, toolApprovals, sessions));
    const conflictsByProject = groupByProject(conflicts);
    const counts = new Map<string, number>();
    for (const project of projects) {
      counts.set(
        project.id,
        countWaiting(
          itemsByProject.get(project.id) ?? NO_INBOX,
          conflictsByProject.get(project.id) ?? NO_CONFLICTS,
          0,
        ),
      );
    }
    return counts;
  }, [inbox, toolApprovals, sessions, conflicts, projects]);
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 6 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );
  const ids = projects.map((p) => p.id);
  const name = (id: UniqueIdentifier) => projects.find((p) => p.id === id)?.name ?? "project";
  const place = (id: UniqueIdentifier) =>
    `position ${ids.indexOf(String(id)) + 1} of ${ids.length} in ${label}`;
  const announcements: Announcements = {
    onDragStart: ({ active }) => `Picked up ${name(active.id)}.`,
    onDragOver: ({ active, over }) =>
      over
        ? `${name(active.id)} is at ${place(over.id)}.`
        : `${name(active.id)} is outside the list.`,
    onDragEnd: ({ active, over }) =>
      over ? `${name(active.id)} dropped at ${place(over.id)}.` : `${name(active.id)} dropped.`,
    onDragCancel: ({ active }) => `Moving ${name(active.id)} cancelled.`,
  };

  const onDragEnd = ({ active, over }: DragEndEvent) => {
    if (fixedOrder || !over || active.id === over.id || !ids.includes(String(active.id))) return;
    const target = ids.indexOf(String(over.id));
    if (target >= 0) void actions.moveTo(String(active.id), target);
  };

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      modifiers={[verticalOnly]}
      onDragEnd={onDragEnd}
      accessibility={{ announcements, screenReaderInstructions }}
    >
      <SortableContext items={ids} strategy={verticalListSortingStrategy}>
        {projects.map((project, index) => {
          if (visible && !visible(project, index)) return null;
          return (
            <SortableProject
              key={project.id}
              project={project}
              sessions={sessionsByProject.get(project.id) ?? NO_SESSIONS}
              hiddenSessionIds={hiddenSessionIds}
              waitingCount={waitingCountByProject.get(project.id) ?? 0}
              position={{ index, count: projects.length }}
              fixedOrder={fixedOrder}
              forceExpand={forceExpand}
              inDrawer={inDrawer}
            />
          );
        })}
      </SortableContext>
    </DndContext>
  );
}
