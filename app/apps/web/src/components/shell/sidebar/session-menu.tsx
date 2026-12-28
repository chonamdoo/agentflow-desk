import {
  Archive,
  ArchiveRestore,
  ClipboardCopy,
  ExternalLink,
  FileCode2,
  FileDown,
  Link2,
  Pencil,
  Pin,
  PinOff,
  Square,
  Trash2,
} from "lucide-react";
import { t } from "@/lib/i18n";
import { EXPORT_HINT, type SessionActions } from "@/lib/session-actions";
import type { RowMenuEntry } from "./row-menu";

/**
 * A session row's menu: open, rename, copy link, copy or download as Markdown, stop (while
 * working), archive or unarchive, and delete permanently when supported.
 */
export function sessionMenuEntries(
  actions: SessionActions,
  startRename: () => void,
  onRequestDelete?: () => void,
  onRequestArchive?: () => void,
): RowMenuEntry[] {
  const entries: RowMenuEntry[] = [
    { label: t("stopAll.open"), icon: <ExternalLink />, onSelect: actions.open },
    ...(actions.canPin
      ? [
          {
            label: actions.pinned ? t("sessionMenu.unpin") : t("sessionMenu.pin"),
            icon: actions.pinned ? <PinOff /> : <Pin />,
            onSelect: actions.togglePin,
            disabled: actions.pinPending,
          },
        ]
      : []),
    { label: t("sessionMenu.rename"), icon: <Pencil />, onSelect: startRename, keepFocus: true },
    { label: t("sessionMenu.copyLink"), icon: <Link2 />, onSelect: () => void actions.copyLink() },
    {
      label: t("sessionMenu.copyMarkdown"),
      hint: EXPORT_HINT,
      icon: <ClipboardCopy />,
      onSelect: actions.copyMarkdown,
    },
    {
      label: t("sessionMenu.downloadMarkdown"),
      hint: EXPORT_HINT,
      icon: <FileDown />,
      onSelect: actions.downloadMarkdown,
    },
    {
      label: t("sessionMenu.copyJson"),
      hint: EXPORT_HINT,
      icon: <FileCode2 />,
      onSelect: actions.copyJson,
    },
    {
      label: t("sessionMenu.downloadJson"),
      hint: EXPORT_HINT,
      icon: <FileDown />,
      onSelect: actions.downloadJson,
    },
  ];
  if (actions.canStop) {
    entries.push({ label: t("sessionMenu.stop"), icon: <Square />, onSelect: actions.stop });
  }
  entries.push(
    "separator",
    actions.archived
      ? { label: t("sessionMenu.unarchive"), icon: <ArchiveRestore />, onSelect: actions.unarchive }
      : {
          label: t("sessionMenu.archive"),
          icon: <Archive />,
          onSelect: onRequestArchive ?? actions.archive,
        },
  );
  if (actions.canDelete && onRequestDelete) {
    entries.push({
      label: t("sessionMenu.delete"),
      hint: actions.deleteBlocked ?? undefined,
      icon: <Trash2 />,
      onSelect: onRequestDelete,
      disabled: actions.deleteBlocked !== null,
      variant: "destructive",
    });
  }
  return entries;
}
