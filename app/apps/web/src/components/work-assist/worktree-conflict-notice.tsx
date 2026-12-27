import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { CircleAlert } from "lucide-react";
import { useClient } from "@/lib/api";
import type { WorktreeConflicts } from "@/lib/api/work-assist-api";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const SHOWN_PAIRS = 3;
const SHOWN_PATHS = 3;

type Conflict = WorktreeConflicts["conflicts"][number];

function SessionLink({ session }: { session: Conflict["sessionA"] }) {
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: session.id }}
      className="break-all font-medium text-[var(--fg)] underline underline-offset-2"
    >
      {session.title}
    </Link>
  );
}

export function WorktreeConflictNotice({
  projectId,
  sessionId,
  className,
}: {
  projectId: string | null | undefined;
  sessionId?: string;
  className?: string;
}) {
  const client = useClient();
  const { t } = useI18n();
  const { data } = useQuery({
    queryKey: ["worktree-conflicts", projectId],
    queryFn: () => client.workAssist.getWorktreeConflicts(projectId ?? ""),
    enabled: Boolean(projectId),
    staleTime: 30_000,
    refetchInterval: 60_000,
    retry: false,
  });
  const conflicts = (data?.conflicts ?? []).filter(
    (c) => !sessionId || c.sessionA.id === sessionId || c.sessionB.id === sessionId,
  );
  if (conflicts.length === 0) return null;
  const more = conflicts.length - SHOWN_PAIRS;
  return (
    <div
      role="status"
      data-testid="worktree-conflict-notice"
      className={cn(
        "flex shrink-0 items-start gap-2 bg-[var(--card)] px-4 py-2 text-left text-2xs text-[var(--fg2)]",
        className,
      )}
    >
      <CircleAlert className="mt-[var(--s0_5u)] size-3.5 shrink-0 text-[var(--fg3)]" />
      <div className="min-w-0 flex-1 space-y-1">
        <p className="text-[var(--fg)]">{t("workAssist.conflict.title")}</p>
        {conflicts.slice(0, SHOWN_PAIRS).map((c) => (
          <div key={`${c.sessionA.id}:${c.sessionB.id}`}>
            <p>
              {sessionId ? (
                <SessionLink session={c.sessionA.id === sessionId ? c.sessionB : c.sessionA} />
              ) : (
                <>
                  <SessionLink session={c.sessionA} /> · <SessionLink session={c.sessionB} />
                </>
              )}
              {" · "}
              {t("workAssist.conflict.files", { count: c.overlappingCount })}
              {c.sameWorktree ? ` · ${t("workAssist.conflict.sameFolder")}` : null}
            </p>
            <p className="break-all font-mono text-[var(--fg3)]">
              {c.overlappingPaths.slice(0, SHOWN_PATHS).join(", ")}
              {c.overlappingCount > SHOWN_PATHS
                ? ` ${t("workAssist.more", { count: c.overlappingCount - SHOWN_PATHS })}`
                : null}
            </p>
          </div>
        ))}
        {more > 0 || data?.truncated ? (
          <p>{t("workAssist.conflict.morePairs", { count: Math.max(more, 0) })}</p>
        ) : null}
      </div>
    </div>
  );
}
