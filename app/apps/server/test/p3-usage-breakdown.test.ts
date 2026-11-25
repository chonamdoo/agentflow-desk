import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { ServiceError } from "../src/services/errors";
import {
  aggregateUsageBreakdown,
  detectRoutineChurn,
  nanodollarsToUsd,
  UNASSIGNED_BUCKET_KEY,
  type UsageBreakdownEventInput,
  type UsageGroupBy,
  usdToNanodollars,
} from "../src/services/usage-breakdown";

function isoAtMinute(minuteOffset: number): string {
  return new Date(Date.UTC(2026, 10, 24, 10, minuteOffset, 0)).toISOString();
}

function expectServiceErrorCode(fn: () => unknown, expectedStatus: number, expectedCode: string) {
  let caught: unknown;
  try {
    fn();
  } catch (error) {
    caught = error;
  }
  expect(caught).toBeInstanceOf(ServiceError);
  const err = caught as ServiceError;
  expect(err.status).toBe(expectedStatus);
  expect(err.code).toBe(expectedCode);
}

describe("p3-usage-breakdown: per-bot/per-routine usage breakdown and routine-churn detector", () => {
  it("flags a 5-minute polling routine with 10/10 no-op wakes as critical polling_churn", () => {
    const events: UsageBreakdownEventInput[] = Array.from({ length: 10 }, (_, idx) => ({
      eventId: `poll-noop-${idx}`,
      sessionId: `sess-poll-${idx}`,
      botId: "bot-inbox-poller",
      routineId: "routine-5m-poller",
      studioId: "studio-ops",
      projectId: "proj-alpha",
      triggerKind: "polling",
      intervalMs: 5 * 60 * 1000,
      outcome: "noop",
      inputTokens: 1200,
      outputTokens: 80,
      costNanodollars: 15_000_000,
      ts: isoAtMinute(idx * 5),
    }));

    const report = aggregateUsageBreakdown(events, { groupBy: "routine" });
    expect(report.buckets).toHaveLength(1);
    expect(report.buckets[0]?.key).toBe("routine-5m-poller");
    expect(report.buckets[0]?.noopRatio).toBe(1);
    expect(report.buckets[0]?.costNanodollars).toBe(150_000_000);
    expect(report.buckets[0]?.costSharePct).toBe(100);

    const churn = report.churnWarnings.find((w) => w.code === "polling_churn");
    expect(churn).toBeDefined();
    expect(churn?.routineId).toBe("routine-5m-poller");
    expect(churn?.severity).toBe("critical");
    expect(churn?.effectiveIntervalMs).toBe(5 * 60 * 1000);
    expect(churn?.totalWakes).toBe(10);
    expect(churn?.noopWakes).toBe(10);
    expect(churn?.noopRatio).toBe(1);
    expect(churn?.costNanodollars).toBe(150_000_000);
  });

  it("handles interval and ratio boundaries accurately (15m exact, 80% exact, 1-wake polling, observed < configured)", () => {
    const exact15mEvents: UsageBreakdownEventInput[] = Array.from({ length: 5 }, (_, idx) => ({
      eventId: `exact15-${idx}`,
      sessionId: `s-exact15-${idx}`,
      routineId: "routine-exact-15m-80pct",
      triggerKind: "polling",
      intervalMs: 15 * 60 * 1000,
      outcome: idx === 0 ? "work_done" : "noop",
      inputTokens: 500,
      outputTokens: 100,
      costNanodollars: 5_000_000,
      ts: isoAtMinute(idx * 15),
    }));
    expect(detectRoutineChurn(exact15mEvents)).toEqual([]);

    const singleWakeShortPoll: UsageBreakdownEventInput[] = [
      {
        eventId: "single-poll",
        sessionId: "s-single",
        routineId: "routine-single-5m",
        triggerKind: "polling",
        intervalMs: 5 * 60 * 1000,
        outcome: "noop",
        inputTokens: 400,
        outputTokens: 50,
        costNanodollars: 2_000_000,
        ts: isoAtMinute(0),
      },
    ];
    const singleWarnings = detectRoutineChurn(singleWakeShortPoll);
    expect(singleWarnings).toHaveLength(1);
    expect(singleWarnings[0]?.code).toBe("polling_churn");
    expect(singleWarnings[0]?.severity).toBe("warning");

    const belowMinWakesNoop: UsageBreakdownEventInput[] = [
      {
        eventId: "two-1",
        sessionId: "s-two-1",
        routineId: "routine-30m-two-wakes",
        triggerKind: "polling",
        intervalMs: 30 * 60 * 1000,
        outcome: "noop",
        inputTokens: 400,
        outputTokens: 50,
        costNanodollars: 2_000_000,
        ts: isoAtMinute(0),
      },
      {
        eventId: "two-2",
        sessionId: "s-two-2",
        routineId: "routine-30m-two-wakes",
        triggerKind: "polling",
        intervalMs: 30 * 60 * 1000,
        outcome: "noop",
        inputTokens: 400,
        outputTokens: 50,
        costNanodollars: 2_000_000,
        ts: isoAtMinute(30),
      },
    ];
    expect(detectRoutineChurn(belowMinWakesNoop)).toEqual([]);

    const runawayConfigured30m: UsageBreakdownEventInput[] = Array.from(
      { length: 4 },
      (_, idx) => ({
        eventId: `runaway-${idx}`,
        sessionId: `s-runaway-${idx}`,
        routineId: "routine-misconfigured-30m",
        triggerKind: "polling",
        intervalMs: 30 * 60 * 1000,
        outcome: "work_done",
        inputTokens: 400,
        outputTokens: 50,
        costNanodollars: 2_000_000,
        ts: isoAtMinute(idx),
      }),
    );
    const runawayWarnings = detectRoutineChurn(runawayConfigured30m);
    expect(runawayWarnings).toHaveLength(1);
    expect(runawayWarnings[0]?.code).toBe("polling_churn");
    expect(runawayWarnings[0]?.effectiveIntervalMs).toBe(60_000);

    const justOver80Pct: UsageBreakdownEventInput[] = Array.from({ length: 1001 }, (_, idx) => ({
      eventId: `p80-${idx}`,
      sessionId: `s-p80-${idx}`,
      routineId: "routine-80-point-02",
      triggerKind: "polling",
      intervalMs: 30 * 60 * 1000,
      outcome: idx < 801 ? "noop" : "work_done",
      inputTokens: 10,
      outputTokens: 10,
      costNanodollars: 100,
      ts: new Date(Date.UTC(2026, 10, 24, 0, 0, 0) + idx * 30 * 60_000).toISOString(),
    }));
    const p80Warnings = detectRoutineChurn(justOver80Pct);
    expect(p80Warnings).toHaveLength(1);
    expect(p80Warnings[0]?.code).toBe("polling_churn");
    expect(p80Warnings[0]?.severity).toBe("warning");

    const justBelow95Pct: UsageBreakdownEventInput[] = Array.from({ length: 1000 }, (_, idx) => ({
      eventId: `p949-${idx}`,
      sessionId: `s-p949-${idx}`,
      routineId: "routine-94-point-9",
      triggerKind: "polling",
      intervalMs: 30 * 60 * 1000,
      outcome: idx < 949 ? "noop" : "work_done",
      inputTokens: 10,
      outputTokens: 10,
      costNanodollars: 100,
      ts: new Date(Date.UTC(2026, 10, 24, 0, 0, 0) + idx * 30 * 60_000).toISOString(),
    }));
    const p949Warnings = detectRoutineChurn(justBelow95Pct);
    expect(p949Warnings).toHaveLength(1);
    expect(p949Warnings[0]?.severity).toBe("warning");
    expect(p949Warnings[0]?.reason).toContain("94.9%");

    const exact57Of100: UsageBreakdownEventInput[] = Array.from({ length: 100 }, (_, idx) => ({
      eventId: `p57-${idx}`,
      sessionId: `s-p57-${idx}`,
      routineId: "routine-exact-57-pct",
      triggerKind: "polling",
      intervalMs: 30 * 60 * 1000,
      outcome: idx < 57 ? "noop" : "work_done",
      inputTokens: 10,
      outputTokens: 10,
      costNanodollars: 100,
      ts: new Date(Date.UTC(2026, 10, 24, 0, 0, 0) + idx * 30 * 60_000).toISOString(),
    }));
    expect(detectRoutineChurn(exact57Of100, { maxNoopRatio: 0.57 })).toEqual([]);
  });

  it("does NOT trigger polling_churn or high_noop_ratio for event-driven webhook/MCP routines doing real work", () => {
    const events: UsageBreakdownEventInput[] = [
      ...Array.from({ length: 8 }, (_, idx) => ({
        eventId: `wh-${idx}`,
        sessionId: `sess-wh-${idx}`,
        botId: "bot-pr-webhook",
        routineId: "routine-github-webhook",
        studioId: "studio-eng",
        projectId: "proj-desk",
        triggerKind: "webhook" as const,
        outcome: "work_done" as const,
        inputTokens: 2500,
        outputTokens: 600,
        costNanodollars: 40_000_000,
        ts: isoAtMinute(idx * 2),
      })),
      ...Array.from({ length: 6 }, (_, idx) => ({
        eventId: `mcp-${idx}`,
        sessionId: `sess-mcp-${idx}`,
        botId: "bot-calendar-mcp",
        routineId: "routine-mcp-events",
        studioId: "studio-ops",
        projectId: "proj-desk",
        triggerKind: "mcp_event" as const,
        outcome: idx === 0 ? ("noop" as const) : ("work_done" as const),
        inputTokens: 1800,
        outputTokens: 450,
        costNanodollars: 35_000_000,
        ts: isoAtMinute(idx * 3),
      })),
    ];

    expect(detectRoutineChurn(events)).toEqual([]);
  });

  it("resolves mixed triggerKinds deterministically regardless of input order and labels manual high-noop accurately", () => {
    const mixed: UsageBreakdownEventInput[] = [
      {
        eventId: "m-1",
        sessionId: "s-m-1",
        routineId: "routine-mixed",
        triggerKind: "cron",
        intervalMs: 5 * 60 * 1000,
        outcome: "noop",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 1_000_000,
        ts: isoAtMinute(0),
      },
      {
        eventId: "m-2",
        sessionId: "s-m-2",
        routineId: "routine-mixed",
        triggerKind: "polling",
        intervalMs: 5 * 60 * 1000,
        outcome: "noop",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 1_000_000,
        ts: isoAtMinute(5),
      },
    ];
    const forward = detectRoutineChurn(mixed);
    const reversed = detectRoutineChurn([...mixed].reverse());
    expect(forward).toEqual(reversed);
    expect(forward[0]?.triggerKind).toBe("polling");

    const manualNoops: UsageBreakdownEventInput[] = Array.from({ length: 4 }, (_, idx) => ({
      eventId: `man-${idx}`,
      sessionId: `s-man-${idx}`,
      routineId: "routine-manual-noop",
      triggerKind: "manual",
      outcome: "noop",
      inputTokens: 100,
      outputTokens: 10,
      costNanodollars: 1_000_000,
      ts: isoAtMinute(idx * 20),
    }));
    const manWarnings = detectRoutineChurn(manualNoops);
    expect(manWarnings[0]?.code).toBe("high_noop_ratio");
    expect(manWarnings[0]?.reason).toContain("Manual routine");
  });

  it("handles high_cost_outlier positive, negative (below 3x or below floor), and absolute threshold cases", () => {
    const belowFloor: UsageBreakdownEventInput[] = [
      {
        eventId: "bf-1",
        sessionId: "s1",
        routineId: "r-a",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 10_000_000,
        ts: isoAtMinute(1),
      },
      {
        eventId: "bf-2",
        sessionId: "s2",
        routineId: "r-b",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 10_000_000,
        ts: isoAtMinute(2),
      },
      {
        eventId: "bf-3",
        sessionId: "s3",
        routineId: "r-c",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 200_000_000,
        ts: isoAtMinute(3),
      },
    ];
    expect(detectRoutineChurn(belowFloor)).toEqual([]);

    const below3x: UsageBreakdownEventInput[] = [
      {
        eventId: "b3-1",
        sessionId: "s1",
        routineId: "r-1",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 200_000_000,
        ts: isoAtMinute(1),
      },
      {
        eventId: "b3-2",
        sessionId: "s2",
        routineId: "r-2",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 200_000_000,
        ts: isoAtMinute(2),
      },
      {
        eventId: "b3-3",
        sessionId: "s3",
        routineId: "r-3",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 599_999_999,
        ts: isoAtMinute(3),
      },
    ];
    expect(detectRoutineChurn(below3x)).toEqual([]);

    const absWarnings = detectRoutineChurn(belowFloor, {
      highCostAbsoluteNanodollars: 150_000_000,
    });
    expect(absWarnings).toHaveLength(1);
    expect(absWarnings[0]?.code).toBe("high_cost_outlier");
    expect(absWarnings[0]?.routineId).toBe("r-c");
    expect(absWarnings[0]?.severity).toBe("critical");

    const zeroCost: UsageBreakdownEventInput[] = [
      {
        eventId: "z-1",
        sessionId: "s-z",
        routineId: "r-zero",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 100,
        outputTokens: 10,
        costNanodollars: 0,
        ts: isoAtMinute(1),
      },
    ];
    expect(detectRoutineChurn(zeroCost)).toEqual([]);
  });

  it("does not double-count reasoningTokens, preserves exact nanodollar parity, protects prototype/reserved keys, and checks all fields on dedup", () => {
    const baseEvents: UsageBreakdownEventInput[] = [
      {
        eventId: "e-1",
        sessionId: "s-1",
        botId: "constructor",
        routineId: "routine-shorts-qa",
        studioId: UNASSIGNED_BUCKET_KEY,
        projectId: "proj-media",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 10,
        outputTokens: 100,
        cacheReadTokens: 20,
        cacheWriteTokens: 5,
        reasoningTokens: 60,
        costNanodollars: 123_456_789,
        ts: isoAtMinute(1),
      },
      {
        eventId: "e-2",
        sessionId: "s-2",
        botId: "bot-blog",
        routineId: "routine-blog-brief",
        studioId: "tpl-blog-cardnews",
        projectId: "proj-media",
        triggerKind: "mcp_event",
        outcome: "work_done",
        inputTokens: 4000,
        outputTokens: 1100,
        costUsd: 0.333333333,
        ts: isoAtMinute(2),
      },
      {
        eventId: "e-3",
        sessionId: "s-3",
        botId: null,
        routineId: null,
        studioId: null,
        projectId: null,
        triggerKind: "manual",
        outcome: "error",
        inputTokens: 300,
        outputTokens: 10,
        ts: isoAtMinute(3),
      },
    ];

    const expectedTotalNano = 123_456_789 + usdToNanodollars(0.333333333);
    const dimensions: readonly UsageGroupBy[] = ["bot", "routine", "studio", "project"];

    for (const groupBy of dimensions) {
      const reportA = aggregateUsageBreakdown(baseEvents, {
        groupBy,
        labels: { "bot-blog": "Blog Bot" },
        unassignedLabel: "No Owner",
      });
      const reportB = aggregateUsageBreakdown([...baseEvents].reverse(), {
        groupBy,
        labels: { "bot-blog": "Blog Bot" },
        unassignedLabel: "No Owner",
      });
      expect(JSON.stringify(reportA)).toBe(JSON.stringify(reportB));

      const bucketNanoSum = reportA.buckets.reduce((sum, b) => sum + b.costNanodollars, 0);
      expect(bucketNanoSum).toBe(expectedTotalNano);
      expect(reportA.totals.costNanodollars).toBe(expectedTotalNano);
      expect(reportA.totals.costUsd).toBe(nanodollarsToUsd(expectedTotalNano));
      expect(reportA.totals.unpricedCount).toBe(1);
    }

    const botReport = aggregateUsageBreakdown(baseEvents, {
      groupBy: "bot",
      labels: { "bot-blog": "Blog Bot" },
      unassignedLabel: "No Owner",
    });
    const ctorBucket = botReport.buckets.find((b) => b.key === "constructor");
    expect(ctorBucket?.label).toBe("constructor");
    expect(ctorBucket?.totalTokens).toBe(135);
    expect(ctorBucket?.reasoningTokens).toBe(60);
    expect(botReport.buckets.find((b) => b.key === "bot-blog")?.label).toBe("Blog Bot");
    expect(botReport.buckets.find((b) => b.isUnassigned)?.label).toBe("No Owner");

    const studioReport = aggregateUsageBreakdown(baseEvents, {
      groupBy: "studio",
      unassignedLabel: "No Studio",
    });
    const literalUnassigned = studioReport.buckets.find(
      (b) => b.key === UNASSIGNED_BUCKET_KEY && !b.isUnassigned,
    );
    const realUnassigned = studioReport.buckets.find((b) => b.isUnassigned);
    expect(literalUnassigned?.label).toBe(UNASSIGNED_BUCKET_KEY);
    expect(realUnassigned?.label).toBe("No Studio");

    const dup = baseEvents[0] as UsageBreakdownEventInput;
    const dedupOff = aggregateUsageBreakdown([dup, dup], {
      groupBy: "bot",
      deduplicateByEventId: false,
    });
    expect(dedupOff.totals.eventCount).toBe(2);
    expect(dedupOff.totals.deduplicatedCount).toBe(0);

    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown([dup, { ...dup, botId: "other-bot" }], {
          groupBy: "bot",
        }),
      409,
      "conflicting_usage_event",
    );
    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown([dup, { ...dup, cacheReadTokens: 999 }], {
          groupBy: "bot",
        }),
      409,
      "conflicting_usage_event",
    );
    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown([dup, { ...dup, ts: isoAtMinute(9) }], {
          groupBy: "bot",
        }),
      409,
      "conflicting_usage_event",
    );
  });

  it("fails closed with exact ServiceError codes on invalid inputs/overflow and imports zero fs/process/.agent-flow modules", () => {
    expectServiceErrorCode(() => usdToNanodollars(-0.01), 400, "invalid_usage_cost");
    expectServiceErrorCode(() => usdToNanodollars(Number.NaN), 400, "invalid_usage_cost");
    expectServiceErrorCode(
      () => usdToNanodollars(Number.POSITIVE_INFINITY),
      400,
      "invalid_usage_cost",
    );
    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown(
          [
            {
              sessionId: "s-bad",
              inputTokens: -5,
              outputTokens: 10,
              costNanodollars: 100,
              ts: isoAtMinute(0),
            },
          ],
          { groupBy: "bot" },
        ),
      400,
      "invalid_usage_event",
    );
    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown(
          [
            {
              sessionId: "s-mismatch",
              inputTokens: 10,
              outputTokens: 10,
              costNanodollars: 500_000_000,
              costUsd: 1.0,
              ts: isoAtMinute(0),
            },
          ],
          { groupBy: "bot" },
        ),
      400,
      "invalid_usage_event",
    );
    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown([], {
          groupBy: "bot",
          churn: { highCostAbsoluteNanodollars: 0 },
        }),
      400,
      "invalid_churn_options",
    );
    expectServiceErrorCode(
      () =>
        aggregateUsageBreakdown(
          [
            {
              eventId: "ov-1",
              sessionId: "s-ov-1",
              botId: "b",
              inputTokens: 1,
              outputTokens: 1,
              costNanodollars: Number.MAX_SAFE_INTEGER,
              ts: isoAtMinute(1),
            },
            {
              eventId: "ov-2",
              sessionId: "s-ov-2",
              botId: "b",
              inputTokens: 1,
              outputTokens: 1,
              costNanodollars: 1,
              ts: isoAtMinute(2),
            },
          ],
          { groupBy: "bot" },
        ),
      400,
      "usage_overflow",
    );

    const modulePath = fileURLToPath(
      new URL("../src/services/usage-breakdown.ts", import.meta.url),
    );
    const source = readFileSync(modulePath, "utf8");
    expect(source).not.toMatch(
      /(?:from|import|require)\s*\(?\s*["'](?:node:)?(?:fs|child_process|net|http)/,
    );
    expect(source).not.toContain(".agent-flow");
    expect(source).not.toContain("ledger.jsonl");
  });
});
