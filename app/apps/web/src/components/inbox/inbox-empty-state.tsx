import type { Session } from "@codeden/contracts";
import { useRouter } from "@tanstack/react-router";
import { Check, TriangleAlert } from "lucide-react";
import { EmptyState } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useI18n } from "@/lib/i18n";
import type { InboxFilter } from "@/lib/inbox";
import { hasRightPanel } from "@/lib/session-workspace";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";

const emptyCopy = {
  all: ["inbox.caughtUpTitle", "inbox.caughtUpBody"],
  asks: ["inbox.asksTitle", "inbox.asksBody"],
  reviews: ["inbox.reviewsTitle", "inbox.reviewsBody"],
  problems: ["inbox.problemsTitle", "inbox.problemsBody"],
} as const;

const actionStyle =
  "h-9 px-3 text-[length:var(--set-help-size)] font-[number:var(--interface-action-weight)] tracking-[var(--set-tracking)] border-line shadow-none pointer-coarse:min-h-11";

function ReviewChanges({ sessions }: { sessions: readonly Session[] }) {
  const { t } = useI18n();
  const router = useRouter();
  const targets = sessions.filter((session) => !session.archivedAt && hasRightPanel(session));
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="outline" className={actionStyle}>
          {t("inbox.viewChanges")}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent className="w-64 max-w-full">
        {targets.length === 0 && (
          <DropdownMenuItem disabled>{t("inbox.noChanges")}</DropdownMenuItem>
        )}
        {targets.map((session) => (
          <DropdownMenuItem
            key={session.id}
            onSelect={() => {
              useLayoutStore.getState().openRightTab("diff");
              void router.navigate({
                to: "/sessions/$sessionId",
                params: { sessionId: session.id },
              });
            }}
          >
            <span className="truncate">
              {session.title?.trim() || session.purpose || session.id}
            </span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function InboxEmptyState({
  filter,
  sessions,
}: {
  filter: InboxFilter;
  sessions: readonly Session[];
}) {
  const { t } = useI18n();
  const router = useRouter({ warn: false });
  const [title, body] = emptyCopy[filter];
  return (
    <EmptyState
      icon={filter === "problems" ? <TriangleAlert /> : <Check />}
      title={t(title)}
      tone={filter === "all" ? "done" : "action"}
      className={cn("flex-1", filter === "all" && "mt-5")}
      action={
        filter === "reviews" ? (
          <ReviewChanges sessions={sessions} />
        ) : filter === "problems" ? (
          <Button
            variant="outline"
            className={actionStyle}
            onClick={() => void router?.navigate({ to: "/incidents" })}
          >
            {t("inbox.reportIncident")}
          </Button>
        ) : undefined
      }
    >
      {t(body)}
    </EmptyState>
  );
}
