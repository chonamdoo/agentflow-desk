import type { Project } from "@codeden/contracts";
import { useProjectActions } from "@/lib/project-actions";
import type { RowMenuEntry } from "./row-menu";

export interface GroupPosition {
  index: number;
  count: number;
}

export function useProjectMenu(
  project: Project,
  position: GroupPosition,
  onArchive?: () => void,
  options?: { fixedOrder?: boolean },
): RowMenuEntry[] {
  const actions = useProjectActions();
  const entries: RowMenuEntry[] = [];
  if (!options?.fixedOrder) {
    entries.push(
      {
        label: project.pinned ? "고정 해제" : "고정",
        onSelect: () => void actions.setPinned(project, !project.pinned),
      },
      "separator",
      {
        label: "위로 이동",
        disabled: position.index === 0,
        onSelect: () => void actions.moveTo(project.id, position.index - 1),
      },
      {
        label: "아래로 이동",
        disabled: position.index >= position.count - 1,
        onSelect: () => void actions.moveTo(project.id, position.index + 1),
      },
    );
  }
  if (onArchive) {
    if (entries.length > 0) entries.push("separator");
    entries.push({
      label: "프로젝트 삭제…",
      variant: "destructive",
      onSelect: onArchive,
    });
  }
  return entries;
}
