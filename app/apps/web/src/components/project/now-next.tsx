import type { ScheduledRun, WorkSummary } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  AlertCircle,
  Bot,
  CalendarClock,
  Layers,
  LoaderCircle,
  SkipForward,
  User,
  Workflow,
} from "lucide-react";
import type { CSSProperties } from "react";
import { toast } from "sonner";
import { SectionLabel } from "@/components/common/bits";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { useClient } from "@/lib/api";
import { automationKeys, useUpcomingRuns } from "@/lib/automations";
import { formatAt } from "@/lib/cron";
import { ageShort, until } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { cn } from "@/lib/utils";

const starterIcon = { user: User, orchestrator: Bot, pm: Bot, automation: Workflow };
function nowState(status: string) {
  if (status === "queued" || status === "waiting") return status;
  return status === "starting" || status === "created" ? "starting" : "running";
}

function NowCard({ work, title }: { work: WorkSummary; title?: string | null }) {
  const { lang, t } = useI18n();
  const connectionLost = useLiveConnectionLost();
  const starter = t("now.startedBy", { who: t(`details.startedBy.${work.startedBy.kind}`) });
  const Icon = starterIcon[work.startedBy.kind];
  const waiting = work.status === "waiting";
  const queued = work.status === "queued";
  const tone = waiting ? "var(--needs)" : queued ? "var(--idle)" : "var(--running)";
  const state = nowState(work.status);
  const badgeLabel = t(`details.status.${state}`);
  const StateGlyph = waiting ? AlertCircle : queued ? Layers : LoaderCircle;
  const body = (
    <>
      <div className="flex items-center gap-2.5">
        <span className="badge" style={{ "--tone": tone } as CSSProperties}>
          <StateGlyph
            className={cn(
              "size-3 shrink-0",
              !waiting && !queued && !connectionLost && "motion-safe:animate-spin",
            )}
          />
          <span>{badgeLabel}</span>
        </span>
        <span className="min-w-0 flex-1 truncate t-ui text-[var(--fg)]">
          {title ?? work.purpose}
        </span>
        <span
          className={cn(
            "shrink-0 font-sans text-[length:var(--t-2xs)] tabular-nums",
            waiting ? "font-semibold text-[var(--needs)]" : "text-[var(--fg4)]",
          )}
          title={`Started ${new Date(work.startedAt).toLocaleString()}`}
        >
          {waiting || queued ? badgeLabel : ageShort(work.startedAt, lang)}
        </span>
      </div>
      <p className="mt-1.5 line-clamp-2 text-2xs leading-relaxed text-[var(--fg3)]">
        {work.progress?.text ?? t(`now.idle.${state}`)}
      </p>
      <div className="mt-1.5 flex items-center gap-2 text-3xs text-[var(--fg4)]">
        <span className="inline-flex items-center gap-1">
          <Icon className="size-3" aria-hidden />
          <span>{starter}</span>
        </span>
        <span aria-hidden="true">·</span>
        <code className="truncate font-mono text-[var(--fg4)]" title="Work key">
          {work.workKey}
        </code>
      </div>
    </>
  );
  const cls =
    "block w-full px-[var(--s4u)] py-[var(--s3_5u)] text-left transition-[background-color,transform] duration-[var(--dur-2)] ease-[var(--e-spring)] [box-shadow:inset_0_-1px_0_var(--line)] last:[box-shadow:none] hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] active:scale-[0.995]";
  if (!work.sessionId)
    return (
      <div className={cls} data-testid="now-card">
        {body}
      </div>
    );
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: work.sessionId }}
      className={cls}
      data-testid="now-card"
    >
      {body}
    </Link>
  );
}

function NextRow({ run }: { run: ScheduledRun }) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const skip = useMutation({
    mutationFn: () => client.automations.skipNext(run.automationId, run.projectId ?? ""),
    onSuccess: (skipped) => {
      toast.success(skipped ? `Skipped the ${formatAt(run.at, lang)} run` : "Nothing left to skip");
      void queryClient.invalidateQueries({ queryKey: automationKeys.all });
    },
    onError: (e) => toast.error("Couldn't skip the run", { description: e.message }),
  });
  return (
    <div
      className={cn("lrow py-2.5 text-[length:var(--t-ui)]", run.skipped && "opacity-65")}
      data-testid="next-run"
      data-skipped={run.skipped || undefined}
      title={`${run.workKey} · ${formatAt(run.at, lang)}`}
    >
      <CalendarClock className="g size-4 shrink-0 text-[var(--fg4)]" />
      <div className="min-w-0">
        {run.projectId ? (
          <Link
            to="/projects/$projectId/automations/$automationId"
            params={{ projectId: run.projectId, automationId: run.automationId }}
            className={cn(
              "block truncate font-medium text-[var(--fg2)] hover:text-[var(--fg)] hover:underline",
              run.skipped && "line-through",
            )}
          >
            {run.name}
          </Link>
        ) : (
          <span className={cn("block truncate text-[var(--fg2)]", run.skipped && "line-through")}>
            {run.name}
          </span>
        )}
        <span className="block font-sans text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
          {until(run.at, lang)}
        </span>
      </div>
      {run.skipped ? (
        <span
          className="chip py-[var(--s0_5u)] font-sans text-[length:var(--t-2xs)]"
          data-tone=""
          style={{ "--tone": "var(--refusal)" } as CSSProperties}
        >
          {t("status.run.skipped")}
        </span>
      ) : (
        <button
          type="button"
          onClick={() => skip.mutate()}
          disabled={skip.isPending || !run.projectId}
          aria-label={`Skip the next ${run.name} run`}
          className="btn sm pointer-coarse:min-h-10"
        >
          <SkipForward className="size-3" /> Skip
        </button>
      )}
    </div>
  );
}

export function NextRuns({ projectId, limit = 6 }: { projectId: string; limit?: number }) {
  const { t } = useI18n();
  const upcoming = useUpcomingRuns(projectId);
  const failed = listQueryFailed(upcoming);
  const runs = upcoming.data ?? [];
  return (
    <div className="lst" data-testid="next-runs">
      {failed && (
        <QueryErrorAlert
          testId="upcoming-error"
          title={t("automations.upcomingError")}
          hint={t("automations.upcomingHint")}
          retryLabel={t("automations.retryUpcoming")}
          retrying={upcoming.isFetching}
          onRetry={() => void upcoming.refetch()}
        />
      )}
      {runs.length === 0 && failed ? null : runs.length === 0 ? (
        <p className="px-4 py-5 text-center text-xs text-[var(--fg3)]">
          {upcoming.isPending ? t("automations.upcomingLoading") : t("automations.upcomingEmpty")}
        </p>
      ) : (
        runs.slice(0, limit).map((r) => <NextRow key={`${r.automationId}-${r.at}`} run={r} />)
      )}
    </div>
  );
}

export function NowNext({
  work,
  projectId,
  titleOf,
}: {
  work: WorkSummary[];
  projectId: string;
  titleOf?: (sessionId: string | null) => string | null;
}) {
  const { t } = useI18n();
  const upcoming = useUpcomingRuns(projectId);
  const upcomingFailed = listQueryFailed(upcoming);
  const upcomingRuns = upcoming.data ?? [];
  const running = work.filter((w) => w.status !== "queued").length;
  const queued = work.length - running;

  if (work.length === 0 && upcomingRuns.length === 0 && !upcomingFailed && !upcoming.isPending) {
    return (
      <div
        data-testid="now-next"
        className="px-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
      >
        <span data-testid="next-runs">{t("now.emptyWithNext")}</span>
      </div>
    );
  }

  return (
    <section
      className="grid grid-cols-[minmax(0,1fr)] gap-[var(--s5u)] lg:grid-cols-[minmax(0,1.55fr)_minmax(0,1fr)]"
      data-testid="now-next"
    >
      <div className="min-w-0">
        <div className="mb-[var(--s2_5u)] flex items-center gap-[var(--s2u)]">
          <SectionLabel>{t("now.title")}</SectionLabel>
          <span className="chip py-[var(--s0_5u)] font-sans text-[length:var(--t-2xs)] tabular-nums">
            {t("now.running", { count: running })}
            {queued > 0 ? ` · ${t("now.queued", { count: queued })}` : ""}
          </span>
        </div>
        {work.length === 0 ? (
          <p className="px-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {t("now.empty")}
          </p>
        ) : (
          <div className="lst">
            {work.map((w) => (
              <NowCard key={w.id} work={w} title={titleOf?.(w.sessionId)} />
            ))}
          </div>
        )}
      </div>
      <div>
        <SectionLabel className="mb-[var(--s2_5u)]">{t("now.next")}</SectionLabel>
        <NextRuns projectId={projectId} limit={5} />
      </div>
    </section>
  );
}
