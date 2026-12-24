import { isWorkTaskSession, type Session } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";
import { useSessionActions } from "@/lib/session-actions";
import type { OpenWork } from "@/lib/work-tasks";
import { useUiStore } from "@/stores/ui";
import { OpenWorkDialog } from "./open-work-dialog";

export function ArchiveWorkDialog() {
  const target = useUiStore((s) => s.archiveWork);
  return target && <ArchiveWork key={target.session.id} {...target} />;
}

function ArchiveWork({ session, work }: { session: Session; work: OpenWork }) {
  const { t } = useI18n();
  const setArchiveWork = useUiStore((s) => s.setArchiveWork);
  const { keepAndArchive, stopAndArchive, archiving } = useSessionActions(session);
  const task = isWorkTaskSession(session);
  const count = work.left ?? work.tasks.length;
  const [title, body] =
    work.left !== undefined
      ? [t("work.archiveLeftTitle", { count }), t("work.sessionLeft")]
      : count === 0
        ? [t("work.unreadTitle"), t("work.unread")]
        : task
          ? [t("work.sessionTitle"), t("work.sessionBody")]
          : [t("work.archiveTitle", { count }), t("work.chatBody")];
  return (
    <OpenWorkDialog
      open
      onOpenChange={(open) => {
        if (!open) setArchiveWork(null);
      }}
      pending={archiving}
      work={work}
      title={title}
      body={body}
      actions={[
        {
          label: t(work.left !== undefined ? "work.retryStop" : "work.stopArchive"),
          destructive: work.left === undefined,
          onSelect: () => stopAndArchive(work),
        },
        { label: t("work.keepArchive"), onSelect: keepAndArchive },
      ]}
    />
  );
}
