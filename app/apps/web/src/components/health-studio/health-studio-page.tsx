import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { RefreshCw } from "lucide-react";
import { useCallback, useState } from "react";
import { Button, DsIcon, FilterChip } from "@/components/ui/design-system";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import type { Translate } from "@/lib/request-error";
import { PageHeader } from "@/routes/page-header";
import { BotHealthPanel } from "./bot-health-panel";
import {
  type CreateReproPlanInput,
  createOncallReproPlan,
  DEFAULT_HEALTH_WINDOW_DAYS,
  decideOncallReproRun,
  describeStudioError,
  fetchBotSkillHealthSummary,
  fetchHillClimbRuns,
  fetchOncallReproRuns,
  HEALTH_WINDOW_OPTIONS,
  type HealthWindowDays,
  isReproAttemptOpen,
  type OncallReproPlan,
  type OncallReproRunsResponse,
  type StartHillClimbInput,
  type StartHillClimbResponse,
  startHillClimbRun,
} from "./health-studio-api";
import { HillClimbPanel } from "./hill-climb-panel";
import { OncallReproPanel } from "./oncall-repro-panel";

export type HealthStudioTab = "health" | "repro" | "hill-climb";

const HEALTH_SUMMARY_KEY = (days: HealthWindowDays) =>
  ["health-studio", "bot-skill-health", days] as const;
const REPRO_RUNS_KEY = ["health-studio", "oncall-repro-runs"] as const;
const REPRO_POLL_MS = 5_000;
const HILL_CLIMB_RUNS_KEY = ["health-studio", "hill-climb-runs"] as const;

export interface HealthStudioPageProps {
  readonly initialTab?: HealthStudioTab;
}

function errorMessage(err: unknown, t: Translate): string | null {
  return err ? describeStudioError(err, t) : null;
}

interface ReproControllerData {
  readonly runs: OncallReproRunsResponse | null;
  readonly loading: boolean;
  readonly fetching: boolean;
  readonly createError: string | null;
  readonly loadError: string | null;
  readonly decisionError: string | null;
  readonly submitting: boolean;
  readonly decidingPlanId: string | null;
  readonly onCreatePlan: (input: CreateReproPlanInput) => Promise<OncallReproPlan | null>;
  readonly onDecidePlan: (
    planId: string,
    decision: "approve" | "reject",
    reason?: string,
  ) => Promise<boolean>;
}

const DISABLED_REPRO_UNAVAILABLE_TEXT = "현재 온콜 자동 재현 기능이 비활성화되어 있습니다.";

export function HealthStudioPage({ initialTab = "health" }: HealthStudioPageProps) {
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const reproAvailable = isCapabilityAvailable(capabilities, "oncall.repro");
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const [reproCreateError, setReproCreateError] = useState<string | null>(null);
  const [reproDecisionError, setReproDecisionError] = useState<string | null>(null);
  const [submittingPlan, setSubmittingPlan] = useState(false);
  const [decidingPlanId, setDecidingPlanId] = useState<string | null>(null);
  const [prevReproAvailable, setPrevReproAvailable] = useState(reproAvailable);
  if (prevReproAvailable !== reproAvailable) {
    setPrevReproAvailable(reproAvailable);
    setReproCreateError(null);
    setReproDecisionError(null);
  }

  const reproQuery = useQuery({
    queryKey: REPRO_RUNS_KEY,
    queryFn: reproAvailable ? () => fetchOncallReproRuns() : skipToken,
    refetchInterval: (query) =>
      query.state.data?.runs.some(isReproAttemptOpen) ? REPRO_POLL_MS : false,
    retry: false,
  });
  const { refetch: refetchRepro } = reproQuery;

  const handleRefresh = useCallback(async () => {
    if (!reproAvailable) return;
    setReproCreateError(null);
    setReproDecisionError(null);
    await refetchRepro();
  }, [refetchRepro, reproAvailable]);

  const handleCreatePlan = useCallback(
    async (input: CreateReproPlanInput): Promise<OncallReproPlan | null> => {
      if (!reproAvailable) return null;
      setSubmittingPlan(true);
      setReproCreateError(null);
      try {
        const created = await createOncallReproPlan(input);
        await queryClient.invalidateQueries({ queryKey: REPRO_RUNS_KEY });
        return created;
      } catch (err) {
        setReproCreateError(errorMessage(err, t));
        return null;
      } finally {
        setSubmittingPlan(false);
      }
    },
    [queryClient, reproAvailable, t],
  );

  const handleDecidePlan = useCallback(
    async (planId: string, decision: "approve" | "reject", reason?: string): Promise<boolean> => {
      if (!reproAvailable) return false;
      setDecidingPlanId(planId);
      setReproDecisionError(null);
      try {
        await decideOncallReproRun(planId, decision, reason);
        await queryClient.invalidateQueries({ queryKey: REPRO_RUNS_KEY });
        return true;
      } catch (err) {
        setReproDecisionError(errorMessage(err, t));
        return false;
      } finally {
        setDecidingPlanId(null);
      }
    },
    [queryClient, reproAvailable, t],
  );

  return (
    <HealthStudioPageView
      initialTab={initialTab}
      repro={
        reproAvailable
          ? {
              runs: reproQuery.data ?? null,
              loading: reproQuery.isPending,
              fetching: reproQuery.isFetching,
              createError: reproCreateError,
              loadError: errorMessage(reproQuery.error, t),
              decisionError: reproDecisionError,
              submitting: submittingPlan,
              decidingPlanId,
              onCreatePlan: (input) => handleCreatePlan(input),
              onDecidePlan: (planId, decision, reason) =>
                handleDecidePlan(planId, decision, reason),
            }
          : null
      }
      reproUnavailableReason={
        reproAvailable || !capabilities ? null : DISABLED_REPRO_UNAVAILABLE_TEXT
      }
      onRefreshRepro={handleRefresh}
    />
  );
}

async function unavailableCreateReproPlan(): Promise<OncallReproPlan | null> {
  return null;
}

async function unavailableDecideReproPlan(): Promise<boolean> {
  return false;
}

function HealthStudioPageView({
  initialTab: activeTab,
  repro,
  reproUnavailableReason,
  onRefreshRepro,
}: {
  readonly initialTab: HealthStudioTab;
  readonly repro: ReproControllerData | null;
  readonly reproUnavailableReason: string | null;
  readonly onRefreshRepro: () => Promise<unknown>;
}) {
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const navigate = useNavigate();
  function selectTab(tab: HealthStudioTab) {
    void navigate({ to: "/health-studio", search: tab === "health" ? {} : { tab } });
  }
  const [windowDays, setWindowDays] = useState<HealthWindowDays>(DEFAULT_HEALTH_WINDOW_DAYS);
  const [hillClimbStartError, setHillClimbStartError] = useState<string | null>(null);
  const [startingHillClimb, setStartingHillClimb] = useState(false);

  const healthQuery = useQuery({
    queryKey: HEALTH_SUMMARY_KEY(windowDays),
    queryFn: () => fetchBotSkillHealthSummary(windowDays),
    retry: false,
  });

  const hillClimbQuery = useQuery({
    queryKey: HILL_CLIMB_RUNS_KEY,
    queryFn: () => fetchHillClimbRuns(),
    retry: false,
  });

  const handleRefreshAll = useCallback(async () => {
    setHillClimbStartError(null);
    await Promise.allSettled([healthQuery.refetch(), onRefreshRepro(), hillClimbQuery.refetch()]);
  }, [healthQuery, hillClimbQuery, onRefreshRepro]);

  const handleStartHillClimb = useCallback(
    async (input: StartHillClimbInput): Promise<StartHillClimbResponse | null> => {
      setStartingHillClimb(true);
      setHillClimbStartError(null);
      try {
        const started = await startHillClimbRun(input);
        await queryClient.invalidateQueries({ queryKey: HILL_CLIMB_RUNS_KEY });
        return started;
      } catch (err) {
        setHillClimbStartError(errorMessage(err, t));
        return null;
      } finally {
        setStartingHillClimb(false);
      }
    },
    [queryClient, t],
  );

  const healthSummary = healthQuery.data ?? null;
  const reproRuns = repro?.runs ?? null;
  const hillClimbRuns = hillClimbQuery.data ?? null;
  const isFetchingAny =
    healthQuery.isFetching || (repro?.fetching ?? false) || hillClimbQuery.isFetching;

  const metaParts: string[] = [];
  if (healthSummary) {
    metaParts.push(`봇 ${healthSummary.summary.totalBots}개`);
  }
  if (reproRuns) {
    metaParts.push(`승인 대기 재현 ${reproRuns.awaitingApproval}건`);
  }
  if (hillClimbRuns) {
    metaParts.push(`힐클라이밍 ${hillClimbRuns.totalRuns}건`);
  }

  return (
    <div
      className="flex h-full min-h-0 flex-col overflow-hidden bg-bg text-fg"
      data-testid="health-studio-page"
    >
      <PageHeader
        icon={<DsIcon name="layers" />}
        title="봇·스킬 건강 스튜디오"
        meta={metaParts.length > 0 ? metaParts.join(" · ") : undefined}
        actions={
          <Button
            size="sm"
            variant="outline"
            aria-label="새로고침"
            className="shrink-0 whitespace-nowrap max-sm:size-11 max-sm:px-0"
            onClick={() => void handleRefreshAll()}
            disabled={isFetchingAny}
            data-testid="health-studio-refresh-btn"
          >
            <RefreshCw className="size-3.5" aria-hidden="true" />
            <span className="max-sm:sr-only">새로고침</span>
          </Button>
        }
      />

      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-line bg-s1 px-4 py-2.5 sm:px-6">
        <fieldset
          className="flex flex-wrap items-center gap-1.5 border-0 p-0"
          aria-label="건강 스튜디오 탭"
          data-testid="health-studio-tabs"
        >
          <FilterChip
            pressed={activeTab === "health"}
            onClick={() => selectTab("health")}
            data-testid="health-studio-tab-health"
          >
            봇·스킬 건강
          </FilterChip>
          <FilterChip
            pressed={activeTab === "repro"}
            onClick={() => selectTab("repro")}
            data-testid="health-studio-tab-repro"
          >
            온콜 자동 재현
            {reproRuns && reproRuns.awaitingApproval > 0 ? ` (${reproRuns.awaitingApproval})` : ""}
          </FilterChip>
          <FilterChip
            pressed={activeTab === "hill-climb"}
            onClick={() => selectTab("hill-climb")}
            data-testid="health-studio-tab-hill-climb"
          >
            힐클라이밍 스튜디오
          </FilterChip>
        </fieldset>

        {activeTab === "health" && (
          <fieldset
            className="flex flex-wrap items-center gap-1.5 border-0 p-0"
            aria-label="집계 기간"
            data-testid="health-studio-window-chips"
          >
            {HEALTH_WINDOW_OPTIONS.map((days) => (
              <FilterChip
                key={days}
                pressed={windowDays === days}
                onClick={() => setWindowDays(days)}
                data-testid={`health-window-${days}d`}
              >
                {days}일
              </FilterChip>
            ))}
          </fieldset>
        )}
      </div>

      <main className="min-h-0 flex-1 overflow-y-auto px-4 py-5 pb-12 sm:px-6">
        <div className="mx-auto max-w-6xl">
          {activeTab === "health" && (
            <BotHealthPanel
              summary={healthSummary}
              loading={healthQuery.isPending}
              error={errorMessage(healthQuery.error, t)}
            />
          )}
          {activeTab === "repro" && (
            <OncallReproPanel
              data={reproRuns}
              loading={repro ? repro.loading : reproUnavailableReason === null}
              error={repro?.createError ?? null}
              loadError={repro ? repro.loadError : reproUnavailableReason}
              decisionError={repro?.decisionError ?? null}
              submitting={repro?.submitting ?? false}
              decidingPlanId={repro?.decidingPlanId ?? null}
              onCreatePlan={repro ? repro.onCreatePlan : unavailableCreateReproPlan}
              onDecidePlan={repro ? repro.onDecidePlan : unavailableDecideReproPlan}
              onRunChanged={() => queryClient.invalidateQueries({ queryKey: REPRO_RUNS_KEY })}
            />
          )}
          {activeTab === "hill-climb" && (
            <HillClimbPanel
              data={hillClimbRuns}
              loading={hillClimbQuery.isPending}
              error={errorMessage(hillClimbQuery.error, t)}
              starting={startingHillClimb}
              startError={hillClimbStartError}
              onStartRun={handleStartHillClimb}
            />
          )}
        </div>
      </main>
    </div>
  );
}
