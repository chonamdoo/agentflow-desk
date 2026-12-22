import type { InboxItem } from "@codeden/contracts";
import { ChevronRight, MessageCircleQuestion } from "lucide-react";
import { useNow } from "@/components/factory-view/hooks";
import { WorkSessionLink } from "@/components/work/work-link";
import { useI18n } from "@/lib/i18n";
import { useProject, useSession } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { elapsedLabel } from "@/lib/work-tasks";
import { FOCUSED_ENTRY, inboxEntryId } from "./inbox-entry";

export function WorkInboxRow({
  item,
  sessionId,
  focused,
}: {
  item: InboxItem;
  sessionId: string;
  focused: boolean;
}) {
  const { t } = useI18n();
  const now = useNow(30_000);
  const project = useProject(item.projectId);
  const session = useSession(sessionId);
  return (
    <li
      id={inboxEntryId(item.id)}
      data-focused={focused || undefined}
      className={cn(focused && FOCUSED_ENTRY)}
    >
      <WorkSessionLink
        sessionId={sessionId}
        data-testid={`inbox-work-${item.id}`}
        className="flex min-h-11 w-full min-w-0 items-center gap-2.5 rounded-[var(--r-md)] bg-[var(--s1,var(--card))] px-3 py-2 text-[length:var(--t-ui)] text-fg transition-colors hover:bg-s2 focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
      >
        <MessageCircleQuestion aria-hidden="true" className="size-4 shrink-0 text-fg3" />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate font-medium">{item.title}</span>
          <span className="truncate text-2xs text-fg3">
            {[project?.name, session?.title].filter(Boolean).join(" · ")}
          </span>
        </span>
        <span className="shrink-0 text-2xs text-fg3 tabular-nums">
          {elapsedLabel({ startedAt: item.createdAt }, now, t)}
        </span>
        <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
      </WorkSessionLink>
    </li>
  );
}
