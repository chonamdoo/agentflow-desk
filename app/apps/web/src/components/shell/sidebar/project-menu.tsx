import type { Project } from "@codeden/contracts";
import { t } from "@/lib/i18n";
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
        label: project.pinned ? t("projectMenu.unpin") : t("projectMenu.pin"),
        onSelect: () => void actions.setPinned(project, !project.pinned),
      },
      "separator",
      {
        label: t("projectMenu.moveUp"),
        disabled: position.index === 0,
        onSelect: () => void actions.moveTo(project.id, position.index - 1),
      },
      {
        label: t("projectMenu.moveDown"),
        disabled: position.index >= position.count - 1,
        onSelect: () => void actions.moveTo(project.id, position.index + 1),
      },
    );
  }
  if (onArchive) {
    if (entries.length > 0) entries.push("separator");
    entries.push({
      label: t("projectMenu.delete"),
      variant: "destructive",
      keepFocus: true,
      onSelect: onArchive,
    });
  }
  return entries;
}
