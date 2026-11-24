import { randomBytes } from "node:crypto";

export const INTERVAL_LADDER_MINUTES = [5, 15, 60, 360, 1440] as const;

export type GovernanceDetectorKind =
  | "spike"
  | "churn"
  | "polling_smell"
  | "no_precheck"
  | "runaway";

export type GovernanceActionKind =
  | "run_less_often"
  | "pause"
  | "edit_instructions"
  | "convert_to_event"
  | "add_precheck"
  | "inspect_run";

export interface GovernanceCard {
  cardId: string;
  detector: GovernanceDetectorKind;
  botId: string;
  routineId: string;
  runId?: string;
  summary: string;
  actions: GovernanceActionKind[];
  nextIntervalMinutes?: number;
  autoAbort?: boolean;
  nextRunState?: "NEEDS_YOU";
  createdAt: number;
}

export interface RoutineGovernanceMetrics {
  botId: string;
  routineId: string;
  triggerKind: "schedule" | "webhook" | "mcp_event" | "email" | "channel";
  intervalMinutes?: number;
  hasPrecheck: boolean;
  runsPerDay: number;
  todayTokens: number;
  last7dDailyTokens: readonly number[];
  recentRuns: ReadonlyArray<{
    runId: string;
    sealedReceipts: number;
    externalStateChanges: number;
  }>;
  recentTickCount: number;
  recentQuietSkipCount: number;
  connectorSupportsEvents: boolean;
}

export interface ActiveRunMetrics {
  botId: string;
  routineId: string;
  runId: string;
  tokensUsed: number;
  tokenBudget: number;
  turnsUsed: number;
  maxTurns?: number;
}

export interface DailyTokenGuardResult {
  allowed: boolean;
  warning: boolean;
  usageRatio: number;
  nextState?: "NEEDS_YOU";
}

export interface EventConversionPlan {
  routineId: string;
  previousScheduleState: "paused";
  webhookPath: string;
  webhookSecret: string;
  reversible: true;
}

const CARD_DEDUP_WINDOW_MS = 24 * 60 * 60_000;
const SPIKE_FLOOR_TOKENS = 50_000;
const CHURN_RUN_COUNT = 5;
const POLLING_SMELL_MAX_INTERVAL = 15;
const POLLING_SMELL_MIN_TICKS = 48;
const POLLING_SMELL_QUIET_RATIO = 0.9;
const NO_PRECHECK_MIN_RUNS_PER_DAY = 24;
const DEFAULT_MAX_RUN_TURNS = 40;

export function nextSlowerInterval(currentMinutes: number): number {
  for (const step of INTERVAL_LADDER_MINUTES) {
    if (step > currentMinutes) return step;
  }
  return INTERVAL_LADDER_MINUTES[INTERVAL_LADDER_MINUTES.length - 1] ?? 1440;
}

export function medianOf(values: readonly number[]): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) return sorted[mid] ?? 0;
  return ((sorted[mid - 1] ?? 0) + (sorted[mid] ?? 0)) / 2;
}

export function evaluateDailyTokenGuard(input: {
  dailyTokensUsed: number;
  dailyTokenCap: number;
  origin: "routine" | "owner";
}): DailyTokenGuardResult {
  if (input.dailyTokenCap <= 0) {
    return {
      allowed: input.origin === "owner",
      warning: true,
      usageRatio: 1,
      nextState: input.origin === "routine" ? "NEEDS_YOU" : undefined,
    };
  }
  const usageRatio = input.dailyTokensUsed / input.dailyTokenCap;
  if (usageRatio >= 1) {
    if (input.origin === "owner") {
      return { allowed: true, warning: true, usageRatio };
    }
    return {
      allowed: false,
      warning: true,
      usageRatio,
      nextState: "NEEDS_YOU",
    };
  }
  return {
    allowed: true,
    warning: usageRatio >= 0.8,
    usageRatio,
  };
}

export function buildEventConversionPlan(routineId: string): EventConversionPlan {
  const slug = randomBytes(12).toString("hex");
  const webhookSecret = randomBytes(24).toString("hex");
  return {
    routineId,
    previousScheduleState: "paused",
    webhookPath: `/hooks/routines/${routineId}/${slug}`,
    webhookSecret,
    reversible: true,
  };
}

export class GovernanceDetectorEngine {
  private readonly lastEmitted = new Map<string, number>();
  private readonly now: () => number;
  private cardSeq = 0;

  constructor(opts: { now?: () => number } = {}) {
    this.now = opts.now ?? Date.now;
  }

  evaluateRoutine(metrics: RoutineGovernanceMetrics): GovernanceCard[] {
    const cards: GovernanceCard[] = [];
    const now = this.now();

    const median7d = medianOf(metrics.last7dDailyTokens);
    const spikeThreshold = Math.max(3 * median7d, SPIKE_FLOOR_TOKENS);
    if (metrics.todayTokens > spikeThreshold) {
      const card = this.maybeEmit(
        "spike",
        metrics.botId,
        metrics.routineId,
        `Token spike: ${metrics.todayTokens} today exceeds threshold ${Math.round(spikeThreshold)}`,
        ["run_less_often", "pause"],
        now,
        {
          nextIntervalMinutes:
            metrics.intervalMinutes !== undefined
              ? nextSlowerInterval(metrics.intervalMinutes)
              : undefined,
        },
      );
      if (card) cards.push(card);
    }

    if (metrics.recentRuns.length >= CHURN_RUN_COUNT) {
      const tail = metrics.recentRuns.slice(-CHURN_RUN_COUNT);
      const allZeroProgress = tail.every(
        (r) => r.sealedReceipts === 0 && r.externalStateChanges === 0,
      );
      if (allZeroProgress) {
        const card = this.maybeEmit(
          "churn",
          metrics.botId,
          metrics.routineId,
          `Churn detected: ${CHURN_RUN_COUNT} consecutive runs produced 0 sealed receipts and 0 external changes`,
          ["pause", "edit_instructions"],
          now,
        );
        if (card) cards.push(card);
      }
    }

    if (
      metrics.triggerKind === "schedule" &&
      metrics.intervalMinutes !== undefined &&
      metrics.intervalMinutes <= POLLING_SMELL_MAX_INTERVAL &&
      metrics.recentTickCount >= POLLING_SMELL_MIN_TICKS
    ) {
      const ratio = metrics.recentQuietSkipCount / metrics.recentTickCount;
      if (ratio >= POLLING_SMELL_QUIET_RATIO) {
        const actions: GovernanceActionKind[] = metrics.connectorSupportsEvents
          ? ["convert_to_event", "run_less_often"]
          : ["run_less_often"];
        const card = this.maybeEmit(
          "polling_smell",
          metrics.botId,
          metrics.routineId,
          `Polling smell: ${Math.round(ratio * 100)}% quiet_skip over ${metrics.recentTickCount} ticks at ${metrics.intervalMinutes}m interval`,
          actions,
          now,
          { nextIntervalMinutes: nextSlowerInterval(metrics.intervalMinutes) },
        );
        if (card) cards.push(card);
      }
    }

    if (
      metrics.triggerKind === "schedule" &&
      !metrics.hasPrecheck &&
      metrics.runsPerDay >= NO_PRECHECK_MIN_RUNS_PER_DAY
    ) {
      const card = this.maybeEmit(
        "no_precheck",
        metrics.botId,
        metrics.routineId,
        `Schedule runs ${metrics.runsPerDay}/day without a Phase-Zero precheck`,
        ["add_precheck", "run_less_often"],
        now,
        {
          nextIntervalMinutes:
            metrics.intervalMinutes !== undefined
              ? nextSlowerInterval(metrics.intervalMinutes)
              : undefined,
        },
      );
      if (card) cards.push(card);
    }

    return cards;
  }

  evaluateActiveRun(run: ActiveRunMetrics): GovernanceCard | null {
    const maxTurns = run.maxTurns ?? DEFAULT_MAX_RUN_TURNS;
    if (run.tokensUsed <= run.tokenBudget && run.turnsUsed <= maxTurns) {
      return null;
    }
    const reason =
      run.tokensUsed > run.tokenBudget
        ? `token budget exceeded (${run.tokensUsed}/${run.tokenBudget})`
        : `turn limit exceeded (${run.turnsUsed}/${maxTurns})`;
    const now = this.now();
    return this.maybeEmit(
      "runaway",
      run.botId,
      run.routineId,
      `Runaway run ${run.runId}: ${reason}`,
      ["pause", "inspect_run"],
      now,
      { runId: run.runId, autoAbort: true, nextRunState: "NEEDS_YOU" },
    );
  }

  private maybeEmit(
    detector: GovernanceDetectorKind,
    botId: string,
    routineId: string,
    summary: string,
    actions: GovernanceActionKind[],
    now: number,
    extra: Partial<GovernanceCard> = {},
  ): GovernanceCard | null {
    const dedupKey = `${detector}:${routineId}`;
    const last = this.lastEmitted.get(dedupKey);
    if (last !== undefined && now - last < CARD_DEDUP_WINDOW_MS) {
      return null;
    }
    this.lastEmitted.set(dedupKey, now);
    this.cardSeq += 1;
    return {
      cardId: `gov_${detector}_${this.cardSeq}`,
      detector,
      botId,
      routineId,
      summary,
      actions,
      createdAt: now,
      ...extra,
    };
  }
}
