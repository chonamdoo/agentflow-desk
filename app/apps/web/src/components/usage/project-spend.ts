import type { UsageBucket, UsageReport, UsageTotals } from "@codeden/contracts";
import { shiftDay } from "./format";

const SPEND_CHART_DAYS = 14;

const NO_USAGE: UsageTotals = {
  inputTokens: 0,
  outputTokens: 0,
  cacheReadTokens: 0,
  cacheWriteTokens: 0,
  reasoningTokens: 0,
  costUsd: 0,
  estimatedCostUsd: 0,
  unpricedTurns: 0,
  turns: 0,
  sessions: 0,
  cacheHitRate: null,
};

export interface ProjectSpend {
  readonly today: UsageTotals;
  readonly last7Days: UsageTotals;
  readonly month: UsageTotals;
  readonly days: readonly { readonly day: string; readonly totals: UsageTotals }[];
  readonly topModel: string | null;
}

export function projectSpendRange(today: string): { from: string; to: string } {
  const monthStart = `${today.slice(0, 8)}01`;
  const chartStart = shiftDay(today, 1 - SPEND_CHART_DAYS);
  return { from: monthStart < chartStart ? monthStart : chartStart, to: today };
}

function addCost(sum: UsageTotals, next: UsageTotals): UsageTotals {
  return {
    ...sum,
    costUsd: sum.costUsd + next.costUsd,
    estimatedCostUsd: sum.estimatedCostUsd + next.estimatedCostUsd,
    unpricedTurns: sum.unpricedTurns + next.unpricedTurns,
    turns: sum.turns + next.turns,
  };
}

export function projectSpend(report: UsageReport, today: string): ProjectSpend {
  const since = (from: string) =>
    report.byDay
      .filter(({ key }) => key >= from && key <= today)
      .reduce((sum, { totals }) => addCost(sum, totals), NO_USAGE);
  const byDay = new Map(report.byDay.map(({ key, totals }) => [key, totals]));
  const top = report.byModel.reduce<UsageBucket | null>(
    (best, model) => (model.totals.costUsd > (best?.totals.costUsd ?? 0) ? model : best),
    null,
  );
  return {
    today: since(today),
    last7Days: since(shiftDay(today, -6)),
    month: since(`${today.slice(0, 8)}01`),
    days: Array.from({ length: SPEND_CHART_DAYS }, (_, i) => {
      const day = shiftDay(today, i + 1 - SPEND_CHART_DAYS);
      return { day, totals: byDay.get(day) ?? NO_USAGE };
    }),
    topModel: top && report.totals.unpricedTurns === 0 ? top.label : null,
  };
}
