import { useState } from "react";
import {
  Badge,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Chip,
  CodeBlock,
  DsIcon,
  type DsStatusTone,
  EmptyView,
  KeyValueList,
  Meter,
  RowSkeleton,
  StatCard,
  Well,
} from "@/components/ui/design-system";
import {
  type HillClimbRunsResponse,
  normalizeHillClimbVerdict,
  type StartHillClimbInput,
  type StartHillClimbResponse,
} from "./health-studio-api";
import { HillClimbForm } from "./hill-climb-form";

const OFFLINE_HILL_CLIMB_CMD =
  "af-skill-eval-loop hill-climb --skill <skill-dir>/SKILL.md --benchmark <sealed-benchmark.json> --max-rounds 3 --layer 0 --format json";

function verdictMeta(verdict: string): { readonly label: string; readonly tone: DsStatusTone } {
  switch (normalizeHillClimbVerdict(verdict)) {
    case "PASS":
      return { label: "개선 통과", tone: "done" };
    case "IMPROVED":
      return { label: "점수 개선됨", tone: "done" };
    case "DISCARDED":
      return { label: "개선 보류", tone: "idle" };
    case "ESCALATE_STEP_BACK":
      return { label: "상한 도달 · 재검토", tone: "needs" };
    case "BLOCKED_ARCH_GAP":
      return { label: "구조 개선 필요", tone: "failed" };
    case "BENCHMARK_TAMPERED":
      return { label: "봉인 검증 실패", tone: "failed" };
    case "BUDGET_EXCEEDED":
      return { label: "예산 상한 도달", tone: "refusal" };
    default:
      return { label: "확인 필요", tone: "idle" };
  }
}

function formatScorePercent(score: number): string {
  if (!Number.isFinite(score)) return "—";
  return `${Math.round(score * 1000) / 10}%`;
}

function formatLiftPoints(delta: number): string {
  if (!Number.isFinite(delta)) return "0.0%p";
  const pts = Math.round(delta * 1000) / 10;
  return `${pts > 0 ? "+" : ""}${pts.toFixed(1)}%p`;
}

export interface HillClimbPanelProps {
  readonly data: HillClimbRunsResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
  readonly starting?: boolean;
  readonly startError?: string | null;
  readonly onStartRun?: (input: StartHillClimbInput) => Promise<StartHillClimbResponse | null>;
}

export function HillClimbPanel({
  data,
  loading,
  error,
  starting = false,
  startError = null,
  onStartRun,
}: HillClimbPanelProps) {
  const [lastStartedRun, setLastStartedRun] = useState<StartHillClimbResponse | null>(null);

  if (loading && !data) {
    return (
      <div className="space-y-4" data-testid="health-studio-hill-climb-loading">
        <RowSkeleton count={2} />
      </div>
    );
  }

  if (error && !data) {
    return (
      <EmptyView
        iconName="warn"
        title="힐클라이밍 기록을 불러오지 못했습니다"
        description={error}
        data-testid="health-studio-hill-climb-error"
      />
    );
  }

  const runs = data?.runs ?? [];
  const cap = data?.hardMaxRoundsCap ?? 3;

  return (
    <div className="space-y-5" data-testid="health-studio-hill-climb-panel">
      <Well
        tone="running"
        className="flex items-start gap-2.5 border border-line text-xs text-fg2"
        data-testid="hill-climb-policy-banner"
      >
        <DsIcon name="shield" size={16} className="mt-0.5 shrink-0 text-[var(--running)]" />
        <span>
          유계 힐클라이밍은 오프라인 기준(유료 호출 0회)으로 최대 {cap}라운드까지만 단조 개선을
          평가합니다. 블라인드 A/B에서 점수가 올라도 소유자가 직접 승인하기 전까지 릴리스 핀은
          교체되지 않습니다.
        </span>
      </Well>

      {data && (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <StatCard label="총 실험" value={data.totalRuns} data-testid="hill-climb-stat-total" />
          <StatCard
            label="개선 통과"
            value={data.passingRuns}
            data-testid="hill-climb-stat-passing"
          />
          <StatCard
            label="재검토 필요"
            value={data.escalatedRuns}
            data-testid="hill-climb-stat-escalated"
          />
          <StatCard
            label="라운드 상한"
            value={`${cap}회`}
            detail="하드 캡"
            data-testid="hill-climb-stat-cap"
          />
        </div>
      )}

      {onStartRun && (
        <HillClimbForm
          hardMaxRoundsCap={cap}
          starting={starting}
          error={startError}
          onStartRun={onStartRun}
          onStarted={(result) => setLastStartedRun(result)}
        />
      )}

      {lastStartedRun && (
        <Well
          tone={verdictMeta(lastStartedRun.run.verdict).tone}
          className="flex flex-wrap items-center justify-between gap-2 border border-line text-xs"
          data-testid="hill-climb-last-run-notice"
        >
          <span>
            방금 실행한{" "}
            <span className="font-mono font-semibold text-fg">{lastStartedRun.run.skillId}</span>{" "}
            시험이 완료되었습니다.
          </span>
          <div className="flex items-center gap-2">
            <Badge tone={verdictMeta(lastStartedRun.run.verdict).tone}>
              {verdictMeta(lastStartedRun.run.verdict).label}
            </Badge>
            <span className="font-mono text-2xs text-fg3">종료 코드 {lastStartedRun.exitCode}</span>
          </div>
        </Well>
      )}

      {runs.length === 0 ? (
        <Card className="border border-line">
          <CardContent className="space-y-4 p-6">
            <EmptyView
              iconName="layers"
              title="아직 오프라인 힐클라이밍 실행 기록이 없습니다"
              description="아래 명령으로 봉인된 벤치마크 기반 블라인드 A/B 개선 실험을 실행하면 결과가 이곳에 집계됩니다."
              data-testid="hill-climb-empty"
            />
            <CodeBlock className="overflow-x-auto text-2xs">{OFFLINE_HILL_CLIMB_CMD}</CodeBlock>
          </CardContent>
        </Card>
      ) : (
        <div className="space-y-3" data-testid="hill-climb-run-list">
          {runs.map((run) => {
            const meta = verdictMeta(run.verdict);
            const bestPct = Math.round(Math.max(0, Math.min(1, run.bestScore)) * 100);
            const winnerLabel =
              run.blindAbWinner === "candidate"
                ? "후보안 우세"
                : run.blindAbWinner === "incumbent"
                  ? "기존안 유지"
                  : "비교 대기";
            return (
              <Card
                key={run.runId}
                className="border border-line"
                data-testid={`hill-climb-card-${run.runId}`}
              >
                <CardHeader className="pb-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <CardTitle className="truncate font-mono text-sm">
                        {run.skillId}{" "}
                        <span className="text-xs font-normal text-fg3">v{run.skillVersion}</span>
                      </CardTitle>
                      <CardDescription>
                        실행 라운드 {run.roundsExecuted} / {run.maxRounds} (누적{" "}
                        {run.cumulativeRoundsUsed} / {run.hardMaxRoundsCap}) · 블라인드 A/B:{" "}
                        {winnerLabel}
                      </CardDescription>
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Chip tone={run.skillLift > 0 ? "done" : "idle"}>
                        향상폭 {formatLiftPoints(run.skillLift)}
                      </Chip>
                      <Badge tone={meta.tone}>{meta.label}</Badge>
                    </div>
                  </div>
                </CardHeader>
                <CardContent className="space-y-3">
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <span className="text-fg3">기준 점수 → 최고 점수</span>
                      <span className="font-mono text-fg tabular-nums">
                        {formatScorePercent(run.baselineScore)} →{" "}
                        {formatScorePercent(run.bestScore)}
                      </span>
                    </div>
                    <Meter value={bestPct} max={100} tone={meta.tone} />
                  </div>

                  {run.rounds.length > 0 && (
                    <div className="space-y-1.5">
                      <p className="text-2xs font-semibold text-fg3">라운드별 단조 개선 추이</p>
                      <div className="space-y-1.5">
                        {run.rounds.map((round) => (
                          <div
                            key={`${run.runId}-r-${round.roundNumber}`}
                            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 text-2xs"
                          >
                            <div className="min-w-0 flex-1">
                              <span className="font-mono font-medium text-fg">
                                라운드 {round.roundNumber}
                              </span>
                              <span className="ml-2 text-fg3">{round.candidateLabel}</span>
                            </div>
                            <div className="flex items-center gap-2 font-mono tabular-nums">
                              <span className="text-fg2">
                                {formatScorePercent(round.incumbentScore)} →{" "}
                                {formatScorePercent(round.candidateScore)} (
                                {formatLiftPoints(round.scoreDelta)})
                              </span>
                              <Badge tone={round.accepted ? "done" : "refusal"}>
                                {round.accepted ? "채택" : "기각"}
                              </Badge>
                            </div>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  <div className="flex flex-wrap items-center gap-1.5">
                    <Chip>
                      {run.paidLlmCalls === 0 ? "유료 호출 0회" : `유료 호출 ${run.paidLlmCalls}회`}
                    </Chip>
                    {run.requiresOwnerApprovalToSwapPin && (
                      <Chip tone="needs">핀 교체: 소유자 승인 필요</Chip>
                    )}
                  </div>

                  <details
                    className="rounded-[var(--r-md)] border border-line bg-s2 px-3.5 py-2.5 text-xs text-fg2"
                    data-testid={`hill-climb-diagnostics-${run.runId}`}
                  >
                    <summary className="cursor-pointer font-medium text-fg">진단 정보</summary>
                    <div className="mt-2.5">
                      <KeyValueList
                        items={[
                          { key: "runId", label: "실행 ID", value: run.runId },
                          {
                            key: "normalizedVerdict",
                            label: "정규화 판정",
                            value: normalizeHillClimbVerdict(run.verdict),
                          },
                          { key: "verdict", label: "원시 판정 코드", value: run.verdict },
                          {
                            key: "sha",
                            label: "벤치마크 봉인",
                            value: run.benchmarkSha256 ?? "—",
                          },
                          {
                            key: "paid",
                            label: "유료 모델 호출",
                            value: String(run.paidLlmCalls),
                          },
                          {
                            key: "pin",
                            label: "릴리스 핀 교체 조건",
                            value: run.requiresOwnerApprovalToSwapPin
                              ? "소유자 승인 필수"
                              : "확인 필요",
                          },
                        ]}
                      />
                    </div>
                  </details>
                </CardContent>
              </Card>
            );
          })}
        </div>
      )}
    </div>
  );
}
