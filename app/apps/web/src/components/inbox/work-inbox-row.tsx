import type { InboxItem } from "@codeden/contracts";
import { ChevronRight } from "lucide-react";
import { WorkSessionLink } from "@/components/work/work-link";
import { WorkStatusBadge } from "@/components/work/work-status";
import { ago } from "@/lib/format";
import { useProject, useSession } from "@/lib/queries";
import { cn } from "@/lib/utils";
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
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate font-medium">{item.title}</span>
          <span className="truncate text-2xs text-fg3">
            {[session?.title, project?.name, ago(item.createdAt)].filter(Boolean).join(" · ")}
          </span>
        </span>
        <WorkStatusBadge status="needs_review" />
        <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
      </WorkSessionLink>
    </li>
  );
}
