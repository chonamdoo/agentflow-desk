import type { Session } from "@codeden/contracts";
import { useRouter } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { type MessageKey, useI18n } from "@/lib/i18n";
import type { InboxFilter, UiInboxFilter } from "@/lib/inbox";
import { hasRightPanel } from "@/lib/session-workspace";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";

const emptyCopy = {
  all: ["inbox.caughtUpTitle", "inbox.caughtUpBody"],
  asks: ["inbox.asksTitle", "inbox.asksBody"],
  reviews: ["inbox.reviewsTitle", "inbox.reviewsBody"],
  problems: ["inbox.problemsTitle", "inbox.problemsBody"],
} as const;

const uiEmptyCopy: Partial<Record<UiInboxFilter, readonly [MessageKey, MessageKey]>> = {
  approve: ["inbox.approveTitle", "inbox.approveBody"],
  triage: ["inbox.triageTitle", "inbox.triageBody"],
};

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
  uiFilter,
  sessions,
}: {
  filter: InboxFilter;
  uiFilter?: UiInboxFilter;
  sessions: readonly Session[];
}) {
  const { t } = useI18n();
  const router = useRouter({ warn: false });
  const [title, body] = (uiFilter && uiEmptyCopy[uiFilter]) ?? emptyCopy[filter];
  return (
    <div
      className={cn(
        "flex flex-1 flex-col items-center justify-center gap-2 px-4 py-12 text-center font-[family-name:var(--set-font)] tracking-[var(--set-tracking)]",
        filter === "all" && "mt-4",
      )}
    >
      <p className="text-[length:var(--t-body)] font-semibold text-fg">{t(title)}</p>
      <p className="max-w-md text-[length:var(--set-help-size)] leading-[var(--set-subtitle-leading)] text-fg3">
        {t(body)}
      </p>
      {filter === "reviews" ? (
        <div className="mt-2">
          <ReviewChanges sessions={sessions} />
        </div>
      ) : filter === "problems" ? (
        <div className="mt-2">
          <Button
            variant="outline"
            className={actionStyle}
            onClick={() => void router?.navigate({ to: "/incidents" })}
          >
            {t("inbox.reportIncident")}
          </Button>
        </div>
      ) : null}
    </div>
  );
}
