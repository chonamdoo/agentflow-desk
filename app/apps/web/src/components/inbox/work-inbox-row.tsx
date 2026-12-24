import type { InboxItem } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronRight, MessageCircleQuestion } from "lucide-react";
import { useNow } from "@/components/factory-view/hooks";
import { WorkSessionLink } from "@/components/work/work-link";
import { useClient } from "@/lib/api";
import { useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useProject, useSession } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { elapsedLabel, workTasksCapability } from "@/lib/work-tasks";
import { FOCUSED_ENTRY, inboxEntryId } from "./inbox-entry";

const ROW =
  "flex min-h-11 w-full min-w-0 items-center gap-2.5 rounded-[var(--r-md)] bg-[var(--s1,var(--card))] px-3 py-2 text-[length:var(--t-ui)] text-fg";
const PRESSABLE =
  "transition-colors hover:bg-s2 focus-visible:outline-2 focus-visible:outline-[var(--ring)]";

function useCanChangeSettings(enabled: boolean): boolean {
  const client = useClient();
  const { data } = useQuery({
    queryKey: ["diagnostics", "realtime-auth-context"] as const,
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    enabled,
    staleTime: 15_000,
    retry: false,
  });
  return data?.mode === "loopback" || data?.mode === "ssh-attach";
}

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
  const flag = workTasksCapability(useCapabilities());
  const turnedOff = flag?.state === "unavailable" && flag.reason === "disabled";
  const canTurnOn = useCanChangeSettings(turnedOff);
  const testId = `inbox-work-${item.id}`;
  const content = (
    <>
      <MessageCircleQuestion aria-hidden="true" className="size-4 shrink-0 text-fg3" />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate font-medium">{item.title}</span>
        <span className="truncate text-2xs text-fg3">
          {[project?.name, session?.title].filter(Boolean).join(" · ")}
        </span>
        {turnedOff && (
          <span className="text-2xs text-fg2">
            {t("inbox.workTurnOn", { setting: t("work.settingLabel") })}
          </span>
        )}
      </span>
      <span className="shrink-0 text-2xs text-fg3 tabular-nums">
        {elapsedLabel({ startedAt: item.createdAt }, now, t)}
      </span>
      {(!turnedOff || canTurnOn) && (
        <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
      )}
    </>
  );
  const row = () => {
    if (!turnedOff)
      return (
        <WorkSessionLink sessionId={sessionId} data-testid={testId} className={cn(ROW, PRESSABLE)}>
          {content}
        </WorkSessionLink>
      );
    if (canTurnOn)
      return (
        <Link
          to="/settings/$section"
          params={{ section: "general" }}
          data-testid={testId}
          className={cn(ROW, PRESSABLE)}
        >
          {content}
        </Link>
      );
    return (
      <div data-testid={testId} className={ROW}>
        {content}
      </div>
    );
  };
  return (
    <li
      id={inboxEntryId(item.id)}
      data-focused={focused || undefined}
      className={cn(focused && FOCUSED_ENTRY)}
    >
      {row()}
    </li>
  );
}
