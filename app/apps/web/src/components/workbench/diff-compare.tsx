import type { DiffAgainst, Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { GitCompareArrows } from "lucide-react";
import {
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import type { ForkRelation, RelatedSession } from "@/lib/fork-origin";
import { ago } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";

/**
 * Comparing a session's code with a related session's (§12.3): the "Compare with" entries of
 * the Diff panel's view menu, and the legend that says which side is which.
 */

const RELATION: Record<ForkRelation, MessageKey> = {
  source: "compare.source",
  fork: "compare.fork",
  handoff: "compare.handoff",
  sibling: "compare.sibling",
};

/** How the Diff panel names a session: its title, else its purpose. */
export const sessionName = (s: Session | undefined) =>
  s ? (s.title ?? s.purpose) : "another session";

/** The view menu's "Compare with" section; nothing when no session is related. */
export function CompareMenuItems({
  related,
  onPick,
}: {
  related: RelatedSession[];
  onPick: (sessionId: string) => void;
}) {
  const { t } = useI18n();
  if (related.length === 0) return null;
  return (
    <>
      <DropdownMenuSeparator />
      <DropdownMenuLabel className="text-2xs">{t("compare.with")}</DropdownMenuLabel>
      {related.map(({ session, relation }) => (
        <DropdownMenuItem key={session.id} onSelect={() => onPick(session.id)}>
          <GitCompareArrows className="text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">{sessionName(session)}</span>
          <span className="shrink-0 text-2xs text-muted-foreground">
            {t(RELATION[relation])}
            {session.archivedAt ? ` · ${t("compare.archived")}` : ""}
          </span>
        </DropdownMenuItem>
      ))}
    </>
  );
}

/**
 * Which side of a comparison is which: `−` lines are the other session's latest checkpoint,
 * `+` lines this session's files as they are now.
 */
export function CompareLegend({
  sessionId,
  other,
  against,
}: {
  /** The session compared with. */
  sessionId: string;
  other: Session | undefined;
  /** Its checkpoint the diff starts from, once loaded. */
  against: DiffAgainst | undefined;
}) {
  const { lang, t } = useI18n();
  const otherName = other ? sessionName(other) : t("compare.another");
  return (
    <div
      className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-0.5 border-b border-border px-3 py-1.5 text-2xs text-muted-foreground"
      data-testid="compare-legend"
    >
      <span className="flex min-w-0 items-center gap-1">
        <span className="font-mono text-diff-del" aria-hidden>
          −
        </span>
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId }}
          className="min-w-0 truncate text-foreground hover:underline"
          title={t("compare.open", { name: otherName })}
        >
          {otherName}
        </Link>
        {against && (
          <span className="shrink-0">
            {t(against.index === 0 ? "time.compareStart" : "time.compareLastTurn", {
              ago: ago(against.at, lang),
            })}
          </span>
        )}
      </span>
      <span className="flex shrink-0 items-center gap-1">
        <span className="font-mono text-diff-add" aria-hidden>
          +
        </span>
        {t("compare.now")}
      </span>
    </div>
  );
}
