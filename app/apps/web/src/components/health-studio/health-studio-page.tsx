import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useCallback, useState } from "react";
import { Button, DsIcon, FilterChip } from "@/components/ui/design-system";
import { PageHeader } from "@/routes/page-header";
import { BotHealthPanel } from "./bot-health-panel";
import {
  type CreateReproPlanInput,
  createOncallReproPlan,
  DEFAULT_HEALTH_WINDOW_DAYS,
  decideOncallReproRun,
  fetchBotSkillHealthSummary,
  fetchHillClimbRuns,
  fetchOncallReproRuns,
  HEALTH_WINDOW_OPTIONS,
  type HealthWindowDays,
  type OncallReproPlan,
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
const HILL_CLIMB_RUNS_KEY = ["health-studio", "hill-climb-runs"] as const;

export interface HealthStudioPageProps {
  readonly initialTab?: HealthStudioTab;
}

function errorMessage(err: unknown): string | null {
  if (!err) return null;
  return err instanceof Error ? err.message : String(err);
}

export function HealthStudioPage({ initialTab = "health" }: HealthStudioPageProps) {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<HealthStudioTab>(initialTab);
  const [windowDays, setWindowDays] = useState<HealthWindowDays>(DEFAULT_HEALTH_WINDOW_DAYS);
  const [reproCreateError, setReproCreateError] = useState<string | null>(null);
  const [reproDecisionError, setReproDecisionError] = useState<string | null>(null);
  const [hillClimbStartError, setHillClimbStartError] = useState<string | null>(null);
  const [submittingPlan, setSubmittingPlan] = useState(false);
  const [decidingPlanId, setDecidingPlanId] = useState<string | null>(null);
  const [startingHillClimb, setStartingHillClimb] = useState(false);

  const healthQuery = useQuery({
    queryKey: HEALTH_SUMMARY_KEY(windowDays),
    queryFn: () => fetchBotSkillHealthSummary(windowDays),
    retry: false,
  });

  const reproQuery = useQuery({
    queryKey: REPRO_RUNS_KEY,
    queryFn: () => fetchOncallReproRuns(),
    retry: false,
  });

  const hillClimbQuery = useQuery({
    queryKey: HILL_CLIMB_RUNS_KEY,
    queryFn: () => fetchHillClimbRuns(),
    retry: false,
  });

  const handleRefreshAll = useCallback(async () => {
    setReproCreateError(null);
    setReproDecisionError(null);
    setHillClimbStartError(null);
    await Promise.allSettled([
      healthQuery.refetch(),
      reproQuery.refetch(),
      hillClimbQuery.refetch(),
    ]);
  }, [healthQuery, hillClimbQuery, reproQuery]);

  const handleStartHillClimb = useCallback(
    async (input: StartHillClimbInput): Promise<StartHillClimbResponse | null> => {
      setStartingHillClimb(true);
      setHillClimbStartError(null);
      try {
        const started = await startHillClimbRun(input);
        await queryClient.invalidateQueries({ queryKey: HILL_CLIMB_RUNS_KEY });
        return started;
      } catch (err) {
        setHillClimbStartError(errorMessage(err));
        return null;
      } finally {
        setStartingHillClimb(false);
      }
    },
    [queryClient],
  );

  const handleCreatePlan = useCallback(
    async (input: CreateReproPlanInput): Promise<OncallReproPlan | null> => {
      setSubmittingPlan(true);
      setReproCreateError(null);
      try {
        const created = await createOncallReproPlan(input);
        await queryClient.invalidateQueries({ queryKey: REPRO_RUNS_KEY });
        return created;
      } catch (err) {
        setReproCreateError(errorMessage(err));
        return null;
      } finally {
        setSubmittingPlan(false);
      }
    },
    [queryClient],
  );

  const handleDecidePlan = useCallback(
    async (planId: string, decision: "approve" | "reject", reason?: string): Promise<boolean> => {
      setDecidingPlanId(planId);
      setReproDecisionError(null);
      try {
        await decideOncallReproRun(planId, decision, reason);
        await queryClient.invalidateQueries({ queryKey: REPRO_RUNS_KEY });
        return true;
      } catch (err) {
        setReproDecisionError(errorMessage(err));
        return false;
      } finally {
        setDecidingPlanId(null);
      }
    },
    [queryClient],
  );

  const healthSummary = healthQuery.data ?? null;
  const reproRuns = reproQuery.data ?? null;
  const hillClimbRuns = hillClimbQuery.data ?? null;
  const isFetchingAny =
    healthQuery.isFetching || reproQuery.isFetching || hillClimbQuery.isFetching;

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
            onClick={() => void handleRefreshAll()}
            disabled={isFetchingAny}
            data-testid="health-studio-refresh-btn"
          >
            <RefreshCw className="mr-1.5 size-3.5" />
            새로고침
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
            onClick={() => setActiveTab("health")}
            data-testid="health-studio-tab-health"
          >
            봇·스킬 건강
          </FilterChip>
          <FilterChip
            pressed={activeTab === "repro"}
            onClick={() => setActiveTab("repro")}
            data-testid="health-studio-tab-repro"
          >
            온콜 자동 재현
            {reproRuns && reproRuns.awaitingApproval > 0 ? ` (${reproRuns.awaitingApproval})` : ""}
          </FilterChip>
          <FilterChip
            pressed={activeTab === "hill-climb"}
            onClick={() => setActiveTab("hill-climb")}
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
              error={errorMessage(healthQuery.error)}
            />
          )}
          {activeTab === "repro" && (
            <OncallReproPanel
              data={reproRuns}
              loading={reproQuery.isPending}
              error={reproCreateError}
              loadError={errorMessage(reproQuery.error)}
              decisionError={reproDecisionError}
              submitting={submittingPlan}
              decidingPlanId={decidingPlanId}
              onCreatePlan={handleCreatePlan}
              onDecidePlan={handleDecidePlan}
            />
          )}
          {activeTab === "hill-climb" && (
            <HillClimbPanel
              data={hillClimbRuns}
              loading={hillClimbQuery.isPending}
              error={errorMessage(hillClimbQuery.error)}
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
