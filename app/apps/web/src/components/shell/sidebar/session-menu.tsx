import { t } from "@/lib/i18n";
import type { SessionActions } from "@/lib/session-actions";
import type { RowMenuEntry } from "./row-menu";

export function sessionMenuEntries(
  actions: SessionActions,
  startRename: () => void,
  onRequestDelete?: () => void,
  onRequestArchive?: () => void,
): RowMenuEntry[] {
  const entries: RowMenuEntry[] = [
    { label: t("stopAll.open"), onSelect: actions.open },
    ...(actions.canPin
      ? [
          {
            label: actions.pinned ? t("sessionMenu.unpin") : t("sessionMenu.pin"),
            onSelect: actions.togglePin,
            disabled: actions.pinPending,
          },
        ]
      : []),
    { label: t("sessionMenu.rename"), onSelect: startRename, keepFocus: true },
    "separator",
    { label: t("sessionMenu.copyLink"), onSelect: () => void actions.copyLink() },
    {
      label: t("sessionMenu.export"),
      hint: t("sessionMenu.exportRedactHint"),
      onSelect: () => undefined,
      children: [
        {
          label: t("sessionMenu.copyMarkdown"),
          onSelect: actions.copyMarkdown,
        },
        {
          label: t("sessionMenu.downloadMarkdown"),
          onSelect: actions.downloadMarkdown,
        },
        {
          label: t("sessionMenu.copyJson"),
          onSelect: actions.copyJson,
        },
        {
          label: t("sessionMenu.downloadJson"),
          onSelect: actions.downloadJson,
        },
      ],
    },
    "separator",
  ];
  if (actions.canStop) {
    entries.push({ label: t("sessionMenu.stop"), onSelect: actions.stop });
  }
  entries.push(
    actions.archived
      ? { label: t("sessionMenu.unarchive"), onSelect: actions.unarchive }
      : {
          label: t("sessionMenu.archive"),
          keepFocus: Boolean(onRequestArchive),
          onSelect: onRequestArchive ?? actions.archive,
        },
  );
  if (actions.canDelete && onRequestDelete) {
    entries.push({
      label: t("sessionMenu.delete"),
      hint: actions.deleteBlocked ?? undefined,
      onSelect: onRequestDelete,
      disabled: actions.deleteBlocked !== null,
      variant: "destructive",
    });
  }
  return entries;
}
