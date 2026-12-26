import {
  type FactoryLimits,
  NO_SIZE_LIMIT,
  type Project,
  spendTodayTokens,
  spendTodayUsd,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useLocation } from "@tanstack/react-router";
import { AlertTriangle, Factory, FileText, Newspaper, Play, SlidersHorizontal } from "lucide-react";
import { type CSSProperties, useState } from "react";
import { toast } from "sonner";
import { NaraNum } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { FactoryNotConnectedError } from "@/lib/api/factory-api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  factoryKeys,
  readyForYouCount,
  useFactoryStatus,
  useGlobalStopSetting,
} from "@/lib/factory";
import { ago, compact, usd } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { AutonomyDialog, ExperimentalBadge } from "./autonomy-dialog";
import { DrainChip } from "./drain-chip";
import { FactoryRunButtons, OpenFactoryViewButton } from "./factory-actions";
import { ChecksColumn, IgnoredColumn, RecentColumn } from "./factory-columns";
import { FactoryGuideButton } from "./factory-guide-triggers";
import { FactoryNotConnectedNotice } from "./factory-not-connected";
import { KillSwitchButton } from "./kill-switch";
import { LessonsCard } from "./lessons-card";
import { LOOP_LABEL } from "./meta";
import { PipelineDiagram } from "./pipeline-diagram";
import { PostMergeWatchSection, pausedReasonLabel } from "./post-merge-watch";
import { PullRequestsCard } from "./pull-requests-card";
import { ScorecardCard } from "./scorecard-card";
import { SPOT_CHECKS_ANCHOR } from "./spot-checks";
import { SpotChecksCard } from "./spot-checks-card";
import { SPEND_UNVERIFIED, StartThrottleNotice } from "./start-throttle-notice";
import { WipChip } from "./wip-chip";
import { WorkerRefusalNotice } from "./worker-refusal-notice";

function Meter(props: {
  label: string;
  value: number | null;
  max: number;
  display: string;
  warn?: boolean;
}) {
  const { label, value, max, display, warn = true } = props;
  const pct = value !== null && max > 0 ? Math.min(100, (value / max) * 100) : 0;
  const tone = !warn
    ? "var(--running)"
    : pct > 85
      ? "var(--failed)"
      : pct > 60
        ? "var(--needs)"
        : "var(--done)";
  return (
    <div className="min-w-[9rem] flex-1 rounded-[var(--r-lg)] bg-[var(--card)] px-3 py-2.5 shadow-[var(--lift-1)]">
      <NaraNum label={label} value={display} />
      {value !== null && (
        <div className="meter mt-2">
          <i style={{ width: `${pct}%`, background: tone }} />
        </div>
      )}
    </div>
  );
}

function LoopState({ state, stopped }: { state: keyof typeof LOOP_LABEL; stopped: boolean }) {
  const loop = LOOP_LABEL[stopped ? "stopped" : state];
  const tone =
    loop.tone === "failed"
      ? "var(--failed)"
      : loop.tone === "waiting"
        ? "var(--needs)"
        : loop.tone === "running"
          ? "var(--running)"
          : undefined;
  return (
    <span
      className="chip shrink-0 py-0.5 text-3xs"
      data-tone={tone ? "" : undefined}
      style={tone ? ({ "--tone": tone } as CSSProperties) : undefined}
      data-testid="factory-loop-state"
    >
      Loop {loop.label.toLowerCase()}
    </span>
  );
}

function sizeText({ maxReviewableLines, maxReviewableFiles }: FactoryLimits): string {
  const parts = [
    maxReviewableLines === NO_SIZE_LIMIT
      ? null
      : `${maxReviewableLines.toLocaleString()} changed lines`,
    maxReviewableFiles === NO_SIZE_LIMIT ? null : `${maxReviewableFiles.toLocaleString()} files`,
  ].filter(Boolean);
  return parts.length > 0 ? `up to ${parts.join(" and ")}` : "no size limit";
}

/**
 * The software / dark factory panel (§10.1, experimental): the live pipeline diagram, the
 * agent pool and budget, merge checks, recent results and the issues ignored for their author.
 */
export function FactoryPanel({ project }: { project: Project }) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const watchAvailable = isCapabilityAvailable(useCapabilities(), "factory.regression_watch");
  const projectId = project.id;
  const client = useClient();
  const queryClient = useQueryClient();
  const { data: f, error: statusError } = useFactoryStatus(projectId);
  const { data: globalFactory } = useGlobalStopSetting();
  // `#spot-checks`: opened from the inbox's spot-check item.
  const hash = useLocation({ select: (l) => l.hash });
  const [limitsOpen, setLimitsOpen] = useState(false);
  const refresh = () => void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
  const fail = (title: string) => (e: Error) => toast.error(title, { description: e.message });
  const resume = useMutation({
    mutationFn: () => client.factory.resume(projectId),
    onSuccess: () => {
      toast.success("Loop resumed");
      refresh();
    },
    onError: fail("Couldn't resume"),
  });
  const digest = useMutation({
    mutationFn: () => client.factory.digest(projectId),
    onSuccess: (d) => {
      toast.success(t("factory.digest.ready", { day: d.day }), {
        description: t("factory.digest.counts", {
          shipped: d.shipped.length,
          rejected: d.rejected.length,
          waiting: d.waiting.length,
        }),
      });
      refresh();
    },
    onError: fail("Couldn't build the digest"),
  });

  if (statusError instanceof FactoryNotConnectedError)
    return (
      <FactoryNotConnectedNotice
        projectId={projectId}
        startThrottle={statusError.startThrottle}
        workerRefusal={statusError.workerRefusal}
      />
    );
  if (!f) return <Skeleton className="h-72 w-full rounded-xl" />;
  const globalStopped = globalFactory?.killSwitch ?? f.globalKillSwitch;
  const stopped = f.killSwitch || globalStopped || f.loopState === "stopped";
  const readyCount = readyForYouCount(f.inProgress);
  const budgetUsd = f.limits.dailyBudget.usd;
  const budgetTokens = f.limits.dailyBudget.tokens;
  const spendUsd = spendTodayUsd(f.spendToday);
  const spendTokens = spendTodayTokens(f.spendToday);
  const useTokenSpend = !budgetUsd && Boolean(budgetTokens) && spendTokens !== null;
  const spendUnverified = Boolean(f.startThrottle);
  const postMergeItems = watchAvailable
    ? [...f.inProgress, ...f.recent].filter((w) => w.postMerge != null)
    : [];

  return (
    <section
      className="overflow-hidden rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[var(--lift-1)]"
      data-testid="factory-panel"
    >
      <div className="flex flex-wrap items-center gap-3 border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/50 px-4 py-3">
        <span className="flex size-8 items-center justify-center rounded-lg border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--ember,var(--primary))] shadow-[inset_0_1px_0_var(--hl)]">
          <Factory className="size-4" />
        </span>
        <div>
          <div className="flex items-center gap-2 text-[14px] font-medium">
            {t(`project.mode.${f.mode}`)}
            {f.experimental && <ExperimentalBadge />}
          </div>
          <div className="text-2xs text-muted-foreground">
            {f.mode === "dark_factory"
              ? "The scout and trusted issues feed the pipelines; "
              : "Trusted GitHub issues feed the pipelines; "}
            {f.limits.autoMerge
              ? "Nara merges when every check passes."
              : "you merge the pull requests."}
          </div>
        </div>
        <div className="ml-auto flex flex-wrap items-center gap-1">
          <OpenFactoryViewButton projectId={projectId} variant="outline" />
          {f.loopState === "paused" && !f.drain && (
            <Button size="sm" onClick={() => resume.mutate()} disabled={resume.isPending}>
              <Play /> Resume
            </Button>
          )}
          <FactoryRunButtons f={f} stopped={stopped} />
          <Button
            size="sm"
            variant="ghost"
            onClick={() => digest.mutate()}
            disabled={digest.isPending}
          >
            <Newspaper /> Digest
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setLimitsOpen(true)}>
            <SlidersHorizontal /> Settings
          </Button>
          <Button size="sm" variant="ghost" asChild>
            <Link to="/projects/$projectId/vision" params={{ projectId }}>
              <FileText /> Vision
            </Link>
          </Button>
          <FactoryGuideButton />
          <KillSwitchButton
            scope={{ projectId }}
            on={f.killSwitch}
            drain={f.drain}
            paused={f.loopState === "paused"}
          />
        </div>
      </div>

      <div className="space-y-4 px-4 py-4">
        {(globalStopped || f.pausedReason || !f.visionExists) && (
          <div
            className="flex flex-wrap items-center gap-2 rounded-lg border border-status-waiting/30 bg-status-waiting/[0.06] px-3 py-2 text-2xs"
            data-testid="factory-paused-banner"
          >
            <AlertTriangle className="size-3.5 text-status-waiting" />
            <span className="min-w-0 flex-1">
              {globalStopped
                ? "The global stop setting is on."
                : !f.visionExists
                  ? "The vision file is missing; the loop will not start work without it."
                  : pausedReasonLabel(f.pausedReason ?? "", isKo)}
            </span>
            {globalFactory?.killSwitch && (
              <KillSwitchButton
                scope="global"
                on
                revision={globalFactory.killSwitchRevision}
                size="xs"
              />
            )}
          </div>
        )}
        <PostMergeWatchSection projectId={projectId} items={postMergeItems} />
        {f.startThrottle && (
          <StartThrottleNotice throttle={f.startThrottle} testId="factory-start-throttle" />
        )}
        {f.workerRefusal && (
          <WorkerRefusalNotice
            refusal={f.workerRefusal}
            projectId={projectId}
            testId="factory-worker-refusal"
          />
        )}
        <div>
          <div className="mb-1 flex items-center gap-2">
            <span className="text-2xs font-medium text-muted-foreground">Pipelines</span>
            <span className="text-3xs text-muted-foreground/80">
              Click an issue to open the agent working on it
            </span>
            <span className="ml-auto flex min-w-0 items-center gap-1.5">
              <WipChip f={f} />
              {f.drain && !stopped ? (
                <DrainChip f={f} />
              ) : (
                <LoopState state={f.loopState} stopped={stopped} />
              )}
            </span>
          </div>
          <PipelineDiagram f={f} />
        </div>
        <div className="flex flex-wrap gap-2">
          <Meter
            label="Spend today"
            value={spendUnverified ? null : useTokenSpend ? (spendTokens ?? 0) : spendUsd}
            max={budgetUsd ?? (useTokenSpend ? (budgetTokens ?? 0) : 0)}
            display={
              spendUnverified
                ? budgetUsd
                  ? `${isKo ? SPEND_UNVERIFIED : "Unverified"} / ${usd(budgetUsd)}`
                  : isKo
                    ? SPEND_UNVERIFIED
                    : "Unverified"
                : budgetUsd
                  ? `${usd(spendUsd)} / ${usd(budgetUsd)}`
                  : useTokenSpend
                    ? `${compact(spendTokens ?? 0)} / ${compact(budgetTokens ?? 0)}`
                    : `${usd(spendUsd)}`
            }
          />
          <Meter
            label="Agents working"
            value={f.activeSessions}
            max={f.limits.maxConcurrentSessions}
            display={`${f.activeSessions} / ${f.limits.maxConcurrentSessions}`}
            warn={false}
          />
          <Meter
            label="PRs in progress"
            value={f.wip.openPrs}
            max={f.wip.limit}
            display={`${f.wip.openPrs} / ${f.wip.limit}`}
            warn={false}
          />
          {f.limits.autoMerge ? (
            <Meter
              label="Merges today"
              value={f.mergesToday}
              max={f.limits.maxMergesPerDay}
              display={`${f.mergesToday} / ${f.limits.maxMergesPerDay}`}
              warn={false}
            />
          ) : (
            <Meter
              label="Ready for you"
              value={readyCount}
              max={Math.max(readyCount, 1)}
              display={`${readyCount} PR${readyCount === 1 ? "" : "s"}`}
              warn={false}
            />
          )}
          <Meter
            label="Failures in a row"
            value={f.consecutiveFailures}
            max={f.limits.pauseAfterConsecutiveFailures}
            display={`${f.consecutiveFailures} / ${f.limits.pauseAfterConsecutiveFailures}`}
          />
        </div>
        <PullRequestsCard projectId={projectId} pullRequests={f.pullRequests} />
        <div className="grid grid-cols-[minmax(0,1fr)] gap-3 lg:grid-cols-3">
          <ChecksColumn projectId={projectId} checks={f.mergeChecks} />
          <RecentColumn projectId={projectId} recent={f.recent} />
          <IgnoredColumn projectId={projectId} ignored={f.ignored} />
        </div>
        <SpotChecksCard
          projectId={projectId}
          spotChecks={f.spotChecks}
          focus={hash === SPOT_CHECKS_ANCHOR}
        />
        <LessonsCard
          projectId={projectId}
          lessons={f.lessons}
          learning={f.tuning.learnFromReviews}
        />
        <ScorecardCard projectId={projectId} />
        {f.lastDigest && (
          <details
            className="rounded-lg border border-border bg-surface px-3 py-2 text-2xs"
            data-testid="factory-last-digest"
          >
            <summary className="cursor-pointer text-muted-foreground">
              {t("factory.digest.title", { day: f.lastDigest.day })}{" "}
              {t("factory.digest.counts", {
                shipped: f.lastDigest.shipped.length,
                rejected: f.lastDigest.rejected.length,
                waiting: f.lastDigest.waiting.length,
              })}
            </summary>
            <pre className="mt-2 font-sans text-2xs leading-relaxed whitespace-pre-wrap text-foreground/85">
              {f.lastDigest.text}
            </pre>
          </details>
        )}
        <p className="text-3xs text-muted-foreground/80">
          {spendUnverified
            ? isKo
              ? `오늘 사용 · ${SPEND_UNVERIFIED}`
              : "Spend today · unverified"
            : spendTokens !== null && spendUsd === 0 && spendTokens > 0
              ? `${compact(spendTokens)} tokens today`
              : `${usd(spendUsd)} spent today`}{" "}
          · trusted:{" "}
          {[f.githubLogin, ...f.limits.trustedAuthors]
            .filter(Boolean)
            .map((l) => `@${l}`)
            .join(", ") || "the GitHub account"}{" "}
          · auto-merge {f.limits.autoMerge ? "on" : "off"} · protected:{" "}
          {f.limits.protectedPaths.join(", ") || "from the vision"} · deploys{" "}
          {f.limits.allowDeploys ? "allowed" : "off"} · CI{" "}
          {f.tuning.requireCi ? "required" : "optional"} · {sizeText(f.limits)}
          {/* As of the panel's last refresh: on factory events, every 30 s while work is in
              flight, every 5 min while idle (`useFactoryStatus`). */}
          {f.lastTickAt && ` · last check ${ago(f.lastTickAt, "en")}`}
        </p>
      </div>
      <AutonomyDialog project={project} open={limitsOpen} onOpenChange={setLimitsOpen} />
    </section>
  );
}
