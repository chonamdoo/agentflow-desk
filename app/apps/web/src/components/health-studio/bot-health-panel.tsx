import { useMemo, useState } from "react";
import {
  Badge,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Chip,
  type DsStatusTone,
  EmptyView,
  FilterChip,
  KeyValueList,
  Meter,
  RowSkeleton,
  StatCard,
} from "@/components/ui/design-system";
import type {
  BotHealthEntry,
  BotHealthStatus,
  BotSkillHealthSummary,
  SkillHealthEntry,
} from "./health-studio-api";

type HealthFilter = "all" | BotHealthStatus;

const HEALTH_STATUS_META: Readonly<
  Record<BotHealthStatus, { readonly label: string; readonly tone: DsStatusTone }>
> = {
  healthy: { label: "정상", tone: "done" },
  degraded: { label: "주의", tone: "needs" },
  failing: { label: "실패", tone: "failed" },
  idle: { label: "쉬는 중", tone: "idle" },
};

const FILTER_OPTIONS: ReadonlyArray<{ readonly id: HealthFilter; readonly label: string }> = [
  { id: "all", label: "전체" },
  { id: "healthy", label: "정상" },
  { id: "degraded", label: "주의" },
  { id: "failing", label: "실패" },
  { id: "idle", label: "쉬는 중" },
];

function formatPercent(ratio: number | null): string {
  if (ratio === null || !Number.isFinite(ratio)) return "—";
  return `${Math.round(ratio * 1000) / 10}%`;
}

function formatUsd(amount: number): string {
  if (!Number.isFinite(amount) || amount <= 0) return "$0.00";
  if (amount < 0.01) return `$${amount.toFixed(4)}`;
  return `$${amount.toFixed(2)}`;
}

function formatTokenCount(count: number): string {
  if (!Number.isFinite(count) || count <= 0) return "0";
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1)}M`;
  if (count >= 1_000) return `${(count / 1_000).toFixed(1)}K`;
  return String(Math.round(count));
}

function botSuccessTone(bot: BotHealthEntry): DsStatusTone {
  return HEALTH_STATUS_META[bot.healthStatus].tone;
}

function resolveSkillSampleCount(skill: SkillHealthEntry): number {
  return skill.sampleCount ?? skill.activationCount ?? 0;
}

function resolveSkillBadge(skill: SkillHealthEntry): {
  readonly label: string;
  readonly tone: DsStatusTone;
} {
  if (skill.failingBots > 0) {
    return { label: `실패 ${skill.failingBots}`, tone: "failed" };
  }
  if (!skill.bundledPresent) {
    return { label: "확인 필요", tone: "needs" };
  }
  if (resolveSkillSampleCount(skill) === 0) {
    return { label: "미계측", tone: "idle" };
  }
  if (skill.healthyBots === 0) {
    return { label: "확인 필요", tone: "needs" };
  }
  return { label: "안정", tone: "done" };
}

export interface BotHealthPanelProps {
  readonly summary: BotSkillHealthSummary | null;
  readonly loading: boolean;
  readonly error: string | null;
}

export function BotHealthPanel({ summary, loading, error }: BotHealthPanelProps) {
  const [filter, setFilter] = useState<HealthFilter>("all");

  const filteredBots = useMemo(() => {
    if (!summary) return [];
    if (filter === "all") return summary.bots;
    return summary.bots.filter((bot) => bot.healthStatus === filter);
  }, [filter, summary]);

  const totalEstimatedCostUsd = useMemo(() => {
    if (!summary) return 0;
    return summary.bots.reduce((acc, bot) => acc + bot.estimatedCostUsd, 0);
  }, [summary]);

  if (loading && !summary) {
    return (
      <div className="space-y-4" data-testid="health-studio-bot-loading">
        <RowSkeleton count={3} />
      </div>
    );
  }

  if (error && !summary) {
    return (
      <EmptyView
        iconName="warn"
        title="봇·스킬 건강 정보를 불러오지 못했습니다"
        description={error}
        data-testid="health-studio-bot-error"
      />
    );
  }

  if (!summary) {
    return (
      <EmptyView
        iconName="layers"
        title="표시할 건강 데이터가 없습니다"
        description="최근 실행 기록이 쌓이면 봇 성공률, 캐시 적중률, 비용 추이가 여기에 표시됩니다."
      />
    );
  }

  const attentionCount = summary.summary.degradedBots + summary.summary.failingBots;

  return (
    <div className="space-y-6" data-testid="health-studio-bot-panel">
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-6">
        <StatCard
          label="전체 봇"
          value={summary.summary.totalBots}
          detail={`최근 ${summary.windowDays}일`}
          data-testid="health-stat-total-bots"
        />
        <StatCard
          label="정상"
          value={summary.summary.healthyBots}
          detail={`쉬는 중 ${summary.summary.idleBots}`}
          data-testid="health-stat-healthy-bots"
        />
        <StatCard
          label="주의·실패"
          value={attentionCount}
          detail={`주의 ${summary.summary.degradedBots} · 실패 ${summary.summary.failingBots}`}
          data-testid="health-stat-attention-bots"
        />
        <StatCard
          label="캐시 적중률"
          value={formatPercent(summary.summary.overallCacheHitRatio)}
          detail="입력 토큰 기준"
          data-testid="health-stat-cache-hit"
        />
        <StatCard
          label="추정 비용"
          value={formatUsd(totalEstimatedCostUsd)}
          detail="원장 단가 집계"
          data-testid="health-stat-cost"
        />
        <StatCard
          label="고정 스킬"
          value={summary.summary.totalPinnedSkills}
          detail={`기본 번들 ${summary.bundledSkillCount}종`}
          data-testid="health-stat-skills"
        />
      </div>

      <section className="space-y-3" aria-label="봇별 건강 상태">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="t-title text-fg">봇별 실행 건강</h2>
            <p className="text-xs text-fg3">
              최근 {summary.windowDays}일간 완료·실패 비율, 캐시 효율, 추정 비용을 원장 기록으로
              집계합니다.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-1.5" data-testid="health-status-filters">
            {FILTER_OPTIONS.map((opt) => (
              <FilterChip
                key={opt.id}
                pressed={filter === opt.id}
                onClick={() => setFilter(opt.id)}
                data-testid={`health-filter-${opt.id}`}
              >
                {opt.label}
              </FilterChip>
            ))}
          </div>
        </div>

        {filteredBots.length === 0 ? (
          <Card flat className="border border-line">
            <CardContent className="p-6 text-center text-xs text-fg3">
              선택한 상태에 해당하는 봇이 없습니다.
            </CardContent>
          </Card>
        ) : (
          <div className="grid grid-cols-1 gap-3 lg:grid-cols-2" data-testid="health-bot-list">
            {filteredBots.map((bot) => {
              const meta = HEALTH_STATUS_META[bot.healthStatus];
              const successPct = bot.successRate === null ? 0 : Math.round(bot.successRate * 100);
              const cachePct = bot.cacheHitRatio === null ? 0 : Math.round(bot.cacheHitRatio * 100);
              return (
                <Card
                  key={bot.botId}
                  className="border border-line"
                  data-testid={`health-bot-card-${bot.botId}`}
                >
                  <CardHeader className="pb-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="min-w-0 flex-1">
                        <CardTitle className="truncate">{bot.displayName}</CardTitle>
                        <CardDescription className="truncate">
                          고정 스킬 {bot.pinnedSkillCount}개 · 턴 {bot.usageTurns}회
                        </CardDescription>
                      </div>
                      <Badge tone={meta.tone} data-testid={`health-bot-status-${bot.botId}`}>
                        {meta.label}
                      </Badge>
                    </div>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    <div className="space-y-1.5">
                      <div className="flex items-center justify-between text-xs">
                        <span className="text-fg3">완료율</span>
                        <span className="font-mono text-fg tabular-nums">
                          {formatPercent(bot.successRate)} ({bot.doneCount} 완료 · {bot.failedCount}{" "}
                          실패 · {bot.openCount} 진행 중)
                        </span>
                      </div>
                      <Meter value={successPct} max={100} tone={botSuccessTone(bot)} />
                    </div>

                    <div className="space-y-1.5">
                      <div className="flex items-center justify-between text-xs">
                        <span className="text-fg3">캐시 적중률</span>
                        <span className="font-mono text-fg tabular-nums">
                          {formatPercent(bot.cacheHitRatio)}
                        </span>
                      </div>
                      <Meter value={cachePct} max={100} tone="running" />
                    </div>

                    <KeyValueList
                      items={[
                        {
                          key: "cost",
                          label: "추정 비용",
                          value: (
                            <span className="font-mono tabular-nums">
                              {formatUsd(bot.estimatedCostUsd)}
                            </span>
                          ),
                        },
                        {
                          key: "tokens",
                          label: "입력·캐시 토큰",
                          value: (
                            <span className="font-mono tabular-nums">
                              {formatTokenCount(bot.inputTokens)} /{" "}
                              {formatTokenCount(bot.cacheReadTokens)}
                            </span>
                          ),
                        },
                      ]}
                    />
                  </CardContent>
                </Card>
              );
            })}
          </div>
        )}
      </section>

      <section className="space-y-3" aria-label="고정 스킬 건강 상태">
        <div>
          <h2 className="t-title text-fg">스킬별 배포·건강 현황</h2>
          <p className="text-xs text-fg3">
            각 스킬이 연결된 봇 수와 정상·실패 분포, 기본 번들 포함 여부를 확인합니다.
          </p>
        </div>

        {summary.skills.length === 0 ? (
          <Card flat className="border border-line">
            <CardContent className="p-6 text-center text-xs text-fg3">
              봇에 고정된 스킬이 아직 없습니다.
            </CardContent>
          </Card>
        ) : (
          <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2" data-testid="health-skill-list">
            {summary.skills.map((skill) => {
              const sampleCount = resolveSkillSampleCount(skill);
              const skillBadge = resolveSkillBadge(skill);
              return (
                <Card
                  key={skill.skillId}
                  flat
                  className="border border-line"
                  data-testid={`health-skill-card-${skill.skillId}`}
                >
                  <CardContent className="flex flex-wrap items-center justify-between gap-2 p-3.5">
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="truncate font-mono text-xs font-semibold text-fg">
                          {skill.skillId}
                        </span>
                        <Chip tone={skill.bundledPresent ? "done" : "needs"}>
                          {skill.bundledPresent ? "기본 번들" : "로컬 전용"}
                        </Chip>
                      </div>
                      <p className="text-2xs text-fg3">
                        연결 봇 {skill.pinnedBotCount}개 · 활성 {skill.activeBots.length}개 · 정상{" "}
                        {skill.healthyBots}개 · 실패 {skill.failingBots}개 ·{" "}
                        {sampleCount > 0 ? `실행 표본 ${sampleCount}회` : "실행 표본 미계측"}
                      </p>
                    </div>
                    <Badge tone={skillBadge.tone}>{skillBadge.label}</Badge>
                  </CardContent>
                </Card>
              );
            })}
          </div>
        )}
      </section>

      <details
        className="rounded-[var(--r-lg)] border border-line bg-s2 px-4 py-3 text-xs text-fg2"
        data-testid="health-studio-diagnostics"
      >
        <summary className="cursor-pointer font-medium text-fg">진단 정보</summary>
        <div className="mt-3">
          <KeyValueList
            items={[
              { key: "schema", label: "스키마", value: summary.schemaVersion },
              { key: "generatedAt", label: "생성 시각", value: summary.generatedAt },
              {
                key: "orphaned",
                label: "미완료 메시지",
                value: String(summary.summary.openOrphanedMessages),
              },
            ]}
          />
        </div>
      </details>
    </div>
  );
}
