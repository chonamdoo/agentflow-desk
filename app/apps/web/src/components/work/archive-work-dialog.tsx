import type { Session } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";
import { useSessionActions } from "@/lib/session-actions";
import { type OpenWork, unconfirmedStart } from "@/lib/work-tasks";
import { useUiStore } from "@/stores/ui";
import { OpenWorkDialog } from "./open-work-dialog";

export function ArchiveWorkDialog() {
  const target = useUiStore((s) => s.archiveWork);
  return target && <ArchiveWork key={target.session.id} {...target} />;
}

function ArchiveWork({ session, work }: { session: Session; work: OpenWork }) {
  const { t } = useI18n();
  const setArchiveWork = useUiStore((s) => s.setArchiveWork);
  const { stopAndArchive, archiving } = useSessionActions(session);
  return (
    <OpenWorkDialog
      open
      onOpenChange={(open) => {
        if (!open) setArchiveWork(null);
      }}
      pending={archiving}
      work={work}
      title={
        work.stopped
          ? t("work.archiveLeftTitle", { count: work.tasks.length })
          : t("work.sessionTitle")
      }
      body={
        !work.stopped
          ? t("work.sessionBody")
          : t(unconfirmedStart(work.tasks) ? "work.sessionLeftStart" : "work.sessionLeftStop")
      }
      actions={[
        {
          label: t(work.stopped ? "work.retryStop" : "work.sessionStop"),
          destructive: !work.stopped,
          onSelect: () => stopAndArchive(work),
        },
      ]}
    />
  );
}
