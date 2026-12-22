import {
  Archive,
  ArchiveRestore,
  ClipboardCopy,
  ExternalLink,
  FileCode2,
  FileDown,
  Link2,
  Pencil,
  Square,
} from "lucide-react";
import type { SessionActions } from "@/lib/session-actions";
import type { Translate } from "@/lib/work-tasks";
import type { RowMenuEntry } from "./row-menu";

/**
 * A session row's menu: open, rename, copy link, copy or download as Markdown, stop (while
 * working), archive or unarchive.
 */
export function sessionMenuEntries(
  actions: SessionActions,
  startRename: () => void,
  t: Translate,
): RowMenuEntry[] {
  const entries: RowMenuEntry[] = [
    { label: t("thread.open"), icon: <ExternalLink />, onSelect: actions.open },
    { label: t("thread.rename"), icon: <Pencil />, onSelect: startRename, keepFocus: true },
    { label: t("thread.copyLink"), icon: <Link2 />, onSelect: () => void actions.copyLink() },
    {
      label: t("thread.copyMarkdown"),
      hint: t("thread.secretsHidden"),
      icon: <ClipboardCopy />,
      onSelect: actions.copyMarkdown,
    },
    {
      label: t("thread.downloadMarkdown"),
      hint: t("thread.secretsHidden"),
      icon: <FileDown />,
      onSelect: actions.downloadMarkdown,
    },
    {
      label: t("thread.copyJson"),
      hint: t("thread.secretsHidden"),
      icon: <FileCode2 />,
      onSelect: actions.copyJson,
    },
    {
      label: t("thread.downloadJson"),
      hint: t("thread.secretsHidden"),
      icon: <FileDown />,
      onSelect: actions.downloadJson,
    },
  ];
  if (actions.canStop)
    entries.push({ label: t("thread.stopSession"), icon: <Square />, onSelect: actions.stop });
  entries.push(
    "separator",
    actions.archived
      ? { label: t("thread.unarchive"), icon: <ArchiveRestore />, onSelect: actions.unarchive }
      : { label: t("thread.archiveSession"), icon: <Archive />, onSelect: actions.archive },
  );
  return entries;
}
