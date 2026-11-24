import { z } from "zod";
import { badRequest, conflict } from "./errors";

export const USAGE_GROUP_BY_DIMENSIONS = ["bot", "routine", "studio", "project"] as const;

export type UsageGroupBy = (typeof USAGE_GROUP_BY_DIMENSIONS)[number];

export const UsageGroupBySchema = z.enum(USAGE_GROUP_BY_DIMENSIONS);

export const ROUTINE_TRIGGER_KINDS = ["polling", "cron", "webhook", "mcp_event", "manual"] as const;

export type RoutineTriggerKind = (typeof ROUTINE_TRIGGER_KINDS)[number];

export const RoutineTriggerKindSchema = z.enum(ROUTINE_TRIGGER_KINDS);

export const USAGE_EVENT_OUTCOMES = ["work_done", "noop", "error"] as const;

export type UsageEventOutcome = (typeof USAGE_EVENT_OUTCOMES)[number];

export const UsageEventOutcomeSchema = z.enum(USAGE_EVENT_OUTCOMES);

export const CHURN_WARNING_CODES = [
  "polling_churn",
  "high_noop_ratio",
  "high_cost_outlier",
] as const;

export type ChurnWarningCode = (typeof CHURN_WARNING_CODES)[number];

export const CHURN_SEVERITIES = ["warning", "critical"] as const;

export type ChurnSeverity = (typeof CHURN_SEVERITIES)[number];

export const NANODOLLARS_PER_USD = 1_000_000_000;
export const DEFAULT_MIN_POLLING_INTERVAL_MS = 15 * 60 * 1000;
export const DEFAULT_MAX_NOOP_RATIO = 0.8;
export const DEFAULT_MIN_WAKES_FOR_NOOP_RATIO = 3;
export const DEFAULT_OUTLIER_MULTIPLIER = 3;
export const DEFAULT_MIN_OUTLIER_COST_NANODOLLARS = 500_000_000;
export const UNASSIGNED_BUCKET_KEY = "__unassigned__";

const SAFE_NONNEG_INT = z
  .number()
  .int()
  .min(0)
  .refine((v) => Number.isSafeInteger(v), "Value must be a safe non-negative integer");

const SAFE_NONNEG_USD = z
  .number()
  .finite()
  .min(0)
  .max(Math.floor(Number.MAX_SAFE_INTEGER / NANODOLLARS_PER_USD));

export function usdToNanodollars(usd: number): number {
  if (!Number.isFinite(usd) || usd < 0) {
    throw badRequest("USD amount must be a finite non-negative number", "invalid_usage_cost");
  }
  const nano = Math.round(usd * NANODOLLARS_PER_USD);
  if (!Number.isSafeInteger(nano) || nano < 0) {
    throw badRequest("USD amount overflows safe nanodollar precision", "invalid_usage_cost");
  }
  return nano;
}

export function nanodollarsToUsd(nanodollars: number): number {
  if (!Number.isSafeInteger(nanodollars) || nanodollars < 0) {
    throw badRequest("Nanodollar amount must be a safe non-negative integer", "invalid_usage_cost");
  }
  return nanodollars / NANODOLLARS_PER_USD;
}

export const UsageBreakdownEventSchema = z
  .object({
    eventId: z.string().trim().min(1).max(160).optional(),
    sessionId: z.string().trim().min(1).max(160),
    botId: z.string().trim().min(1).max(160).nullable().optional(),
    routineId: z.string().trim().min(1).max(160).nullable().optional(),
    studioId: z.string().trim().min(1).max(160).nullable().optional(),
    projectId: z.string().trim().min(1).max(160).nullable().optional(),
    triggerKind: RoutineTriggerKindSchema.default("manual"),
    intervalMs: SAFE_NONNEG_INT.nullable().optional(),
    outcome: UsageEventOutcomeSchema.default("work_done"),
    inputTokens: SAFE_NONNEG_INT,
    outputTokens: SAFE_NONNEG_INT,
    cacheReadTokens: SAFE_NONNEG_INT.default(0),
    cacheWriteTokens: SAFE_NONNEG_INT.default(0),
    reasoningTokens: SAFE_NONNEG_INT.default(0),
    costNanodollars: SAFE_NONNEG_INT.optional(),
    costUsd: SAFE_NONNEG_USD.optional(),
    ts: z.string().datetime(),
  })
  .strict()
  .superRefine((ev, ctx) => {
    if (ev.costNanodollars !== undefined && ev.costUsd !== undefined) {
      const converted = Math.round(ev.costUsd * NANODOLLARS_PER_USD);
      if (Math.abs(converted - ev.costNanodollars) > 1) {
        ctx.addIssue({
          code: "custom",
          path: ["costNanodollars"],
          message: "costNanodollars disagrees with costUsd",
        });
      }
    }
  });

export type UsageBreakdownEventInput = z.input<typeof UsageBreakdownEventSchema>;
export type UsageBreakdownEvent = z.output<typeof UsageBreakdownEventSchema>;

export const ChurnDetectionOptionsSchema = z
  .object({
    minPollingIntervalMs: z.number().int().positive().default(DEFAULT_MIN_POLLING_INTERVAL_MS),
    maxNoopRatio: z.number().min(0).max(1).default(DEFAULT_MAX_NOOP_RATIO),
    minWakesForNoopRatio: z.number().int().min(1).default(DEFAULT_MIN_WAKES_FOR_NOOP_RATIO),
    outlierMultiplier: z.number().finite().min(1).default(DEFAULT_OUTLIER_MULTIPLIER),
    minOutlierCostNanodollars: SAFE_NONNEG_INT.default(DEFAULT_MIN_OUTLIER_COST_NANODOLLARS),
    highCostAbsoluteNanodollars: SAFE_NONNEG_INT.optional(),
  })
  .strict();

export type ChurnDetectionOptions = z.input<typeof ChurnDetectionOptionsSchema>;

export interface UsageBreakdownOptions {
  groupBy: UsageGroupBy;
  labels?: Readonly<Record<string, string>>;
  unassignedLabel?: string;
  deduplicateByEventId?: boolean;
  churn?: ChurnDetectionOptions;
}

export interface UsageBreakdownBucket {
  key: string;
  label: string;
  eventCount: number;
  sessionCount: number;
  workDoneCount: number;
  noopCount: number;
  errorCount: number;
  noopRatio: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  reasoningTokens: number;
  totalTokens: number;
  costNanodollars: number;
  costUsd: number;
  costSharePct: number;
}

export interface UsageBreakdownTotals {
  eventCount: number;
  deduplicatedCount: number;
  sessionCount: number;
  workDoneCount: number;
  noopCount: number;
  errorCount: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  reasoningTokens: number;
  totalTokens: number;
  costNanodollars: number;
  costUsd: number;
}

export interface RoutineChurnWarning {
  routineId: string;
  code: ChurnWarningCode;
  severity: ChurnSeverity;
  triggerKind: RoutineTriggerKind;
  effectiveIntervalMs: number | null;
  totalWakes: number;
  noopWakes: number;
  workDoneWakes: number;
  noopRatio: number;
  costNanodollars: number;
  costUsd: number;
  reason: string;
  recommendation: string;
}

export interface UsageBreakdownReport {
  groupBy: UsageGroupBy;
  buckets: UsageBreakdownBucket[];
  totals: UsageBreakdownTotals;
  churnWarnings: RoutineChurnWarning[];
}

interface NormalizedEvent {
  eventId: string | undefined;
  sessionId: string;
  botId: string | null;
  routineId: string | null;
  studioId: string | null;
  projectId: string | null;
  triggerKind: RoutineTriggerKind;
  intervalMs: number | null;
  outcome: UsageEventOutcome;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  reasoningTokens: number;
  costNanodollars: number;
  tsMs: number;
}

function toSafeNumber(value: bigint, label: string): number {
  if (value < 0n || value > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw badRequest(`${label} exceeds safe integer range`, "usage_overflow");
  }
  return Number(value);
}

function roundRatio(numerator: number, denominator: number): number {
  if (denominator <= 0) return 0;
  return Math.round((numerator / denominator) * 10_000) / 10_000;
}

function roundPct(part: bigint, total: bigint): number {
  if (total <= 0n) return 0;
  const scaled = (part * 10_000n) / total;
  return Number(scaled) / 100;
}

function normalizeEvents(
  rawEvents: readonly UsageBreakdownEventInput[],
  deduplicateByEventId: boolean,
): { events: NormalizedEvent[]; deduplicatedCount: number } {
  const seenById = new Map<string, NormalizedEvent>();
  const out: NormalizedEvent[] = [];
  let deduplicatedCount = 0;

  for (const raw of rawEvents) {
    const parsed = UsageBreakdownEventSchema.safeParse(raw);
    if (!parsed.success) {
      throw badRequest(z.prettifyError(parsed.error), "invalid_usage_event");
    }
    const ev = parsed.data;
    const costNanodollars =
      ev.costNanodollars !== undefined
        ? ev.costNanodollars
        : ev.costUsd !== undefined
          ? usdToNanodollars(ev.costUsd)
          : 0;
    const tsMs = Date.parse(ev.ts);
    if (Number.isNaN(tsMs)) {
      throw badRequest("Invalid event timestamp", "invalid_usage_event");
    }
    const normalized: NormalizedEvent = {
      eventId: ev.eventId,
      sessionId: ev.sessionId,
      botId: ev.botId ?? null,
      routineId: ev.routineId ?? null,
      studioId: ev.studioId ?? null,
      projectId: ev.projectId ?? null,
      triggerKind: ev.triggerKind,
      intervalMs: ev.intervalMs ?? null,
      outcome: ev.outcome,
      inputTokens: ev.inputTokens,
      outputTokens: ev.outputTokens,
      cacheReadTokens: ev.cacheReadTokens,
      cacheWriteTokens: ev.cacheWriteTokens,
      reasoningTokens: ev.reasoningTokens,
      costNanodollars,
      tsMs,
    };

    if (deduplicateByEventId && normalized.eventId !== undefined) {
      const existing = seenById.get(normalized.eventId);
      if (existing) {
        if (
          existing.costNanodollars !== normalized.costNanodollars ||
          existing.inputTokens !== normalized.inputTokens ||
          existing.outputTokens !== normalized.outputTokens ||
          existing.sessionId !== normalized.sessionId ||
          existing.outcome !== normalized.outcome
        ) {
          throw conflict(
            `Conflicting duplicate usage eventId: ${normalized.eventId}`,
            "conflicting_usage_event",
          );
        }
        deduplicatedCount += 1;
        continue;
      }
      seenById.set(normalized.eventId, normalized);
    }

    out.push(normalized);
  }

  return { events: out, deduplicatedCount };
}

function dimensionKeyFor(event: NormalizedEvent, groupBy: UsageGroupBy): string {
  switch (groupBy) {
    case "bot":
      return event.botId ?? UNASSIGNED_BUCKET_KEY;
    case "routine":
      return event.routineId ?? UNASSIGNED_BUCKET_KEY;
    case "studio":
      return event.studioId ?? UNASSIGNED_BUCKET_KEY;
    case "project":
      return event.projectId ?? UNASSIGNED_BUCKET_KEY;
  }
}

function isScheduledTrigger(kind: RoutineTriggerKind): boolean {
  return kind === "polling" || kind === "cron";
}

function computeMedianBigInt(sortedAsc: readonly bigint[]): bigint {
  if (sortedAsc.length === 0) return 0n;
  const mid = Math.floor(sortedAsc.length / 2);
  if (sortedAsc.length % 2 === 1) {
    return sortedAsc[mid] ?? 0n;
  }
  const left = sortedAsc[mid - 1] ?? 0n;
  const right = sortedAsc[mid] ?? 0n;
  return (left + right) / 2n;
}

function inferMedianIntervalMs(timestampsMs: readonly number[]): number | null {
  if (timestampsMs.length < 2) return null;
  const sorted = [...timestampsMs].sort((a, b) => a - b);
  const gaps: number[] = [];
  for (let i = 1; i < sorted.length; i += 1) {
    const prev = sorted[i - 1] as number;
    const curr = sorted[i] as number;
    const delta = curr - prev;
    if (delta > 0) gaps.push(delta);
  }
  if (gaps.length === 0) return null;
  gaps.sort((a, b) => a - b);
  const mid = Math.floor(gaps.length / 2);
  if (gaps.length % 2 === 1) {
    return gaps[mid] ?? null;
  }
  const left = gaps[mid - 1] ?? 0;
  const right = gaps[mid] ?? 0;
  return Math.round((left + right) / 2);
}

interface RoutineAccumulator {
  routineId: string;
  triggerKind: RoutineTriggerKind;
  minConfiguredIntervalMs: number | null;
  timestampsMs: number[];
  totalWakes: number;
  noopWakes: number;
  workDoneWakes: number;
  costNanodollars: bigint;
}

function selectPrimaryTriggerKind(
  current: RoutineTriggerKind,
  incoming: RoutineTriggerKind,
): RoutineTriggerKind {
  if (isScheduledTrigger(current)) return current;
  if (isScheduledTrigger(incoming)) return incoming;
  if (current === "webhook" || current === "mcp_event") return current;
  return incoming;
}

export function detectRoutineChurn(
  rawEvents: readonly UsageBreakdownEventInput[],
  rawOptions: ChurnDetectionOptions = {},
  deduplicateByEventId = true,
): RoutineChurnWarning[] {
  const parsedOpts = ChurnDetectionOptionsSchema.safeParse(rawOptions);
  if (!parsedOpts.success) {
    throw badRequest(z.prettifyError(parsedOpts.error), "invalid_churn_options");
  }
  const opts = parsedOpts.data;
  const { events } = normalizeEvents(rawEvents, deduplicateByEventId);
  return detectRoutineChurnFromNormalized(events, opts);
}

function detectRoutineChurnFromNormalized(
  events: readonly NormalizedEvent[],
  opts: z.output<typeof ChurnDetectionOptionsSchema>,
): RoutineChurnWarning[] {
  const byRoutine = new Map<string, RoutineAccumulator>();

  for (const ev of events) {
    if (!ev.routineId) continue;
    let acc = byRoutine.get(ev.routineId);
    if (!acc) {
      acc = {
        routineId: ev.routineId,
        triggerKind: ev.triggerKind,
        minConfiguredIntervalMs: ev.intervalMs !== null && ev.intervalMs > 0 ? ev.intervalMs : null,
        timestampsMs: [],
        totalWakes: 0,
        noopWakes: 0,
        workDoneWakes: 0,
        costNanodollars: 0n,
      };
      byRoutine.set(ev.routineId, acc);
    } else {
      acc.triggerKind = selectPrimaryTriggerKind(acc.triggerKind, ev.triggerKind);
      if (ev.intervalMs !== null && ev.intervalMs > 0) {
        acc.minConfiguredIntervalMs =
          acc.minConfiguredIntervalMs === null
            ? ev.intervalMs
            : Math.min(acc.minConfiguredIntervalMs, ev.intervalMs);
      }
    }
    acc.timestampsMs.push(ev.tsMs);
    acc.totalWakes += 1;
    if (ev.outcome === "noop") {
      acc.noopWakes += 1;
    } else if (ev.outcome === "work_done") {
      acc.workDoneWakes += 1;
    }
    acc.costNanodollars += BigInt(ev.costNanodollars);
  }

  const routines = Array.from(byRoutine.values());
  const positiveCostsAsc = routines
    .map((r) => r.costNanodollars)
    .filter((c) => c > 0n)
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  const medianCost = computeMedianBigInt(positiveCostsAsc);
  const multiplierScaled = BigInt(Math.round(opts.outlierMultiplier * 1000));
  const minOutlierCost = BigInt(opts.minOutlierCostNanodollars);
  const absOutlierCost =
    opts.highCostAbsoluteNanodollars !== undefined
      ? BigInt(opts.highCostAbsoluteNanodollars)
      : null;

  const warnings: RoutineChurnWarning[] = [];

  for (const r of routines) {
    const costNano = toSafeNumber(r.costNanodollars, "Routine costNanodollars");
    const costUsd = nanodollarsToUsd(costNano);
    const noopRatio = roundRatio(r.noopWakes, r.totalWakes);
    const scheduled = isScheduledTrigger(r.triggerKind);
    const effectiveIntervalMs =
      r.minConfiguredIntervalMs ?? (scheduled ? inferMedianIntervalMs(r.timestampsMs) : null);

    const shortInterval =
      scheduled && effectiveIntervalMs !== null && effectiveIntervalMs < opts.minPollingIntervalMs;
    const highNoop = r.totalWakes >= opts.minWakesForNoopRatio && noopRatio > opts.maxNoopRatio;

    if (scheduled && (shortInterval || highNoop)) {
      const severity: ChurnSeverity =
        (shortInterval && highNoop) || noopRatio >= 0.95 ? "critical" : "warning";
      const parts: string[] = [];
      if (shortInterval && effectiveIntervalMs !== null) {
        const mins = Math.round((effectiveIntervalMs / 60_000) * 10) / 10;
        parts.push(`interval ${mins}m < ${opts.minPollingIntervalMs / 60_000}m`);
      }
      if (highNoop) {
        parts.push(
          `no-op wake ratio ${Math.round(noopRatio * 100)}% (${r.noopWakes}/${r.totalWakes}) > ${Math.round(opts.maxNoopRatio * 100)}%`,
        );
      }
      warnings.push({
        routineId: r.routineId,
        code: "polling_churn",
        severity,
        triggerKind: r.triggerKind,
        effectiveIntervalMs,
        totalWakes: r.totalWakes,
        noopWakes: r.noopWakes,
        workDoneWakes: r.workDoneWakes,
        noopRatio,
        costNanodollars: costNano,
        costUsd,
        reason: `Polling routine churn detected: ${parts.join("; ")}`,
        recommendation:
          "Replace tight polling with Webhooks or MCP Events, increase interval >= 15m, or add a deterministic Phase-Zero precheck.",
      });
    } else if (!scheduled && highNoop) {
      warnings.push({
        routineId: r.routineId,
        code: "high_noop_ratio",
        severity: noopRatio >= 0.95 ? "critical" : "warning",
        triggerKind: r.triggerKind,
        effectiveIntervalMs,
        totalWakes: r.totalWakes,
        noopWakes: r.noopWakes,
        workDoneWakes: r.workDoneWakes,
        noopRatio,
        costNanodollars: costNano,
        costUsd,
        reason: `Event-driven routine has high no-op ratio ${Math.round(noopRatio * 100)}% (${r.noopWakes}/${r.totalWakes})`,
        recommendation:
          "Add a deterministic Phase-Zero pre-filter before waking the model on no-op events.",
      });
    }

    const meetsMinFloor = r.costNanodollars >= minOutlierCost;
    const relativeOutlier =
      positiveCostsAsc.length >= 3 &&
      medianCost > 0n &&
      r.costNanodollars * 1000n >= medianCost * multiplierScaled;
    const absoluteOutlier = absOutlierCost !== null && r.costNanodollars >= absOutlierCost;

    if ((meetsMinFloor && relativeOutlier) || absoluteOutlier) {
      warnings.push({
        routineId: r.routineId,
        code: "high_cost_outlier",
        severity:
          absoluteOutlier || (medianCost > 0n && r.costNanodollars >= medianCost * 5n)
            ? "critical"
            : "warning",
        triggerKind: r.triggerKind,
        effectiveIntervalMs,
        totalWakes: r.totalWakes,
        noopWakes: r.noopWakes,
        workDoneWakes: r.workDoneWakes,
        noopRatio,
        costNanodollars: costNano,
        costUsd,
        reason: absoluteOutlier
          ? `Routine spend $${costUsd.toFixed(4)} exceeded absolute threshold`
          : `Routine spend $${costUsd.toFixed(4)} is >= ${opts.outlierMultiplier}x median routine spend`,
        recommendation:
          "Consolidate overlapping routines, trim repeated context payloads, or enforce tighter turn/cost caps.",
      });
    }
  }

  warnings.sort((a, b) => {
    if (a.severity !== b.severity) return a.severity === "critical" ? -1 : 1;
    if (a.costNanodollars !== b.costNanodollars) return b.costNanodollars - a.costNanodollars;
    const idCmp = a.routineId.localeCompare(b.routineId);
    if (idCmp !== 0) return idCmp;
    return a.code.localeCompare(b.code);
  });

  return warnings;
}

interface BucketAccumulator {
  key: string;
  eventCount: number;
  sessions: Set<string>;
  workDoneCount: number;
  noopCount: number;
  errorCount: number;
  inputTokens: bigint;
  outputTokens: bigint;
  cacheReadTokens: bigint;
  cacheWriteTokens: bigint;
  reasoningTokens: bigint;
  costNanodollars: bigint;
}

export function aggregateUsageBreakdown(
  rawEvents: readonly UsageBreakdownEventInput[],
  options: UsageBreakdownOptions,
): UsageBreakdownReport {
  const validGroupBy = UsageGroupBySchema.safeParse(options.groupBy);
  if (!validGroupBy.success) {
    throw badRequest(
      `Unsupported groupBy dimension: ${String(options.groupBy)}`,
      "invalid_group_by",
    );
  }
  const churnOpts = ChurnDetectionOptionsSchema.parse(options.churn ?? {});
  const deduplicate = options.deduplicateByEventId ?? true;
  const { events, deduplicatedCount } = normalizeEvents(rawEvents, deduplicate);

  const bucketsMap = new Map<string, BucketAccumulator>();
  const allSessions = new Set<string>();
  let totalInput = 0n;
  let totalOutput = 0n;
  let totalCacheRead = 0n;
  let totalCacheWrite = 0n;
  let totalReasoning = 0n;
  let totalCostNano = 0n;
  let totalWorkDone = 0;
  let totalNoop = 0;
  let totalError = 0;

  for (const ev of events) {
    const key = dimensionKeyFor(ev, validGroupBy.data);
    let bucket = bucketsMap.get(key);
    if (!bucket) {
      bucket = {
        key,
        eventCount: 0,
        sessions: new Set<string>(),
        workDoneCount: 0,
        noopCount: 0,
        errorCount: 0,
        inputTokens: 0n,
        outputTokens: 0n,
        cacheReadTokens: 0n,
        cacheWriteTokens: 0n,
        reasoningTokens: 0n,
        costNanodollars: 0n,
      };
      bucketsMap.set(key, bucket);
    }

    bucket.eventCount += 1;
    bucket.sessions.add(ev.sessionId);
    allSessions.add(ev.sessionId);
    if (ev.outcome === "work_done") {
      bucket.workDoneCount += 1;
      totalWorkDone += 1;
    } else if (ev.outcome === "noop") {
      bucket.noopCount += 1;
      totalNoop += 1;
    } else {
      bucket.errorCount += 1;
      totalError += 1;
    }

    const inTok = BigInt(ev.inputTokens);
    const outTok = BigInt(ev.outputTokens);
    const crTok = BigInt(ev.cacheReadTokens);
    const cwTok = BigInt(ev.cacheWriteTokens);
    const rTok = BigInt(ev.reasoningTokens);
    const cost = BigInt(ev.costNanodollars);

    bucket.inputTokens += inTok;
    bucket.outputTokens += outTok;
    bucket.cacheReadTokens += crTok;
    bucket.cacheWriteTokens += cwTok;
    bucket.reasoningTokens += rTok;
    bucket.costNanodollars += cost;

    totalInput += inTok;
    totalOutput += outTok;
    totalCacheRead += crTok;
    totalCacheWrite += cwTok;
    totalReasoning += rTok;
    totalCostNano += cost;
  }

  const unassignedLabel = options.unassignedLabel ?? "unassigned";
  const buckets: UsageBreakdownBucket[] = Array.from(bucketsMap.values()).map((b) => {
    const inputTokens = toSafeNumber(b.inputTokens, "Bucket inputTokens");
    const outputTokens = toSafeNumber(b.outputTokens, "Bucket outputTokens");
    const cacheReadTokens = toSafeNumber(b.cacheReadTokens, "Bucket cacheReadTokens");
    const cacheWriteTokens = toSafeNumber(b.cacheWriteTokens, "Bucket cacheWriteTokens");
    const reasoningTokens = toSafeNumber(b.reasoningTokens, "Bucket reasoningTokens");
    const totalTokens = toSafeNumber(
      b.inputTokens + b.outputTokens + b.cacheReadTokens + b.cacheWriteTokens + b.reasoningTokens,
      "Bucket totalTokens",
    );
    const costNanodollars = toSafeNumber(b.costNanodollars, "Bucket costNanodollars");
    return {
      key: b.key,
      label: b.key === UNASSIGNED_BUCKET_KEY ? unassignedLabel : (options.labels?.[b.key] ?? b.key),
      eventCount: b.eventCount,
      sessionCount: b.sessions.size,
      workDoneCount: b.workDoneCount,
      noopCount: b.noopCount,
      errorCount: b.errorCount,
      noopRatio: roundRatio(b.noopCount, b.eventCount),
      inputTokens,
      outputTokens,
      cacheReadTokens,
      cacheWriteTokens,
      reasoningTokens,
      totalTokens,
      costNanodollars,
      costUsd: nanodollarsToUsd(costNanodollars),
      costSharePct: roundPct(b.costNanodollars, totalCostNano),
    };
  });

  buckets.sort((a, b) => {
    if (a.costNanodollars !== b.costNanodollars) return b.costNanodollars - a.costNanodollars;
    if (a.totalTokens !== b.totalTokens) return b.totalTokens - a.totalTokens;
    if (a.eventCount !== b.eventCount) return b.eventCount - a.eventCount;
    return a.key.localeCompare(b.key);
  });

  const totalsCostNano = toSafeNumber(totalCostNano, "Totals costNanodollars");
  const totals: UsageBreakdownTotals = {
    eventCount: events.length,
    deduplicatedCount,
    sessionCount: allSessions.size,
    workDoneCount: totalWorkDone,
    noopCount: totalNoop,
    errorCount: totalError,
    inputTokens: toSafeNumber(totalInput, "Totals inputTokens"),
    outputTokens: toSafeNumber(totalOutput, "Totals outputTokens"),
    cacheReadTokens: toSafeNumber(totalCacheRead, "Totals cacheReadTokens"),
    cacheWriteTokens: toSafeNumber(totalCacheWrite, "Totals cacheWriteTokens"),
    reasoningTokens: toSafeNumber(totalReasoning, "Totals reasoningTokens"),
    totalTokens: toSafeNumber(
      totalInput + totalOutput + totalCacheRead + totalCacheWrite + totalReasoning,
      "Totals totalTokens",
    ),
    costNanodollars: totalsCostNano,
    costUsd: nanodollarsToUsd(totalsCostNano),
  };

  const churnWarnings = detectRoutineChurnFromNormalized(events, churnOpts);

  return {
    groupBy: validGroupBy.data,
    buckets,
    totals,
    churnWarnings,
  };
}
