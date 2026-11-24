import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  aggregateUsageBreakdown,
  detectRoutineChurn,
  nanodollarsToUsd,
  UNASSIGNED_BUCKET_KEY,
  type UsageBreakdownEventInput,
  type UsageGroupBy,
  usdToNanodollars,
} from "../src/services/usage-breakdown";

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-usage-breakdown-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

function isoAtMinute(minuteOffset: number): string {
  return new Date(Date.UTC(2026, 10, 24, 10, minuteOffset, 0)).toISOString();
}

describe("P1-A6 Per-Bot / Per-Routine Usage Breakdown & Routine-Churn Detector", () => {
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

  it("infers tight polling interval from timestamps when intervalMs is omitted and flags polling_churn", () => {
    const events: UsageBreakdownEventInput[] = Array.from({ length: 6 }, (_, idx) => ({
      eventId: `inferred-cron-${idx}`,
      sessionId: `sess-cron-${idx}`,
      botId: "bot-status-cron",
      routineId: "routine-cron-inferred",
      triggerKind: "cron",
      outcome: idx === 0 ? "work_done" : "noop",
      inputTokens: 800,
      outputTokens: 100,
      costNanodollars: 10_000_000,
      ts: isoAtMinute(idx * 4),
    }));

    const warnings = detectRoutineChurn(events);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]?.code).toBe("polling_churn");
    expect(warnings[0]?.effectiveIntervalMs).toBe(4 * 60 * 1000);
    expect(warnings[0]?.severity).toBe("critical");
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

    const warnings = detectRoutineChurn(events);
    expect(warnings).toEqual([]);
  });

  it("flags high_noop_ratio (not polling_churn) when an event-driven webhook fires >80% no-op wakes", () => {
    const events: UsageBreakdownEventInput[] = Array.from({ length: 10 }, (_, idx) => ({
      eventId: `noisy-wh-${idx}`,
      sessionId: `sess-noisy-${idx}`,
      routineId: "routine-noisy-webhook",
      triggerKind: "webhook",
      outcome: idx === 0 ? "work_done" : "noop",
      inputTokens: 900,
      outputTokens: 50,
      costNanodollars: 12_000_000,
      ts: isoAtMinute(idx * 2),
    }));

    const warnings = detectRoutineChurn(events);
    expect(warnings.map((w) => w.code)).toEqual(["high_noop_ratio"]);
    expect(warnings[0]?.noopRatio).toBe(0.9);
  });

  it("detects high_cost_outlier routines accurately against median spend", () => {
    const events: UsageBreakdownEventInput[] = [
      {
        eventId: "r1",
        sessionId: "s1",
        routineId: "routine-normal-a",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 1000,
        outputTokens: 200,
        costNanodollars: 100_000_000,
        ts: isoAtMinute(1),
      },
      {
        eventId: "r2",
        sessionId: "s2",
        routineId: "routine-normal-b",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 1000,
        outputTokens: 200,
        costNanodollars: 120_000_000,
        ts: isoAtMinute(2),
      },
      {
        eventId: "r3",
        sessionId: "s3",
        routineId: "routine-normal-c",
        triggerKind: "mcp_event",
        outcome: "work_done",
        inputTokens: 1000,
        outputTokens: 200,
        costNanodollars: 140_000_000,
        ts: isoAtMinute(3),
      },
      {
        eventId: "r4",
        sessionId: "s4",
        routineId: "routine-runaway-cost",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 180_000,
        outputTokens: 24_000,
        costNanodollars: 1_850_000_000,
        ts: isoAtMinute(4),
      },
    ];

    const warnings = detectRoutineChurn(events);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]?.code).toBe("high_cost_outlier");
    expect(warnings[0]?.routineId).toBe("routine-runaway-cost");
    expect(warnings[0]?.severity).toBe("critical");
  });

  it("preserves exact nanodollar sum parity across all 4 dimensions and is strictly deterministic and idempotent", () => {
    const baseEvents: UsageBreakdownEventInput[] = [
      {
        eventId: "e-1",
        sessionId: "s-1",
        botId: "bot-shorts",
        routineId: "routine-shorts-qa",
        studioId: "tpl-shorts-sketch",
        projectId: "proj-media",
        triggerKind: "webhook",
        outcome: "work_done",
        inputTokens: 1234,
        outputTokens: 567,
        cacheReadTokens: 890,
        cacheWriteTokens: 120,
        reasoningTokens: 45,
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
        costNanodollars: 777_777,
        ts: isoAtMinute(3),
      },
    ];

    const expectedTotalNano = 123_456_789 + usdToNanodollars(0.333333333) + 777_777;
    const dimensions: readonly UsageGroupBy[] = ["bot", "routine", "studio", "project"];

    for (const groupBy of dimensions) {
      const reportA = aggregateUsageBreakdown(baseEvents, { groupBy });
      const reportB = aggregateUsageBreakdown([...baseEvents].reverse(), { groupBy });
      expect(JSON.stringify(reportA)).toBe(JSON.stringify(reportB));

      const bucketNanoSum = reportA.buckets.reduce((sum, b) => sum + b.costNanodollars, 0);
      expect(bucketNanoSum).toBe(expectedTotalNano);
      expect(reportA.totals.costNanodollars).toBe(expectedTotalNano);
      expect(reportA.totals.costUsd).toBe(nanodollarsToUsd(expectedTotalNano));
      expect(reportA.buckets.some((b) => b.key === UNASSIGNED_BUCKET_KEY)).toBe(true);
    }

    const withDuplicate = [...baseEvents, baseEvents[0] as UsageBreakdownEventInput];
    const dedupReport = aggregateUsageBreakdown(withDuplicate, { groupBy: "bot" });
    expect(dedupReport.totals.deduplicatedCount).toBe(1);
    expect(dedupReport.totals.costNanodollars).toBe(expectedTotalNano);

    expect(() =>
      aggregateUsageBreakdown(
        [
          baseEvents[0] as UsageBreakdownEventInput,
          { ...(baseEvents[0] as UsageBreakdownEventInput), costNanodollars: 999_999_999 },
        ],
        { groupBy: "bot" },
      ),
    ).toThrow(/Conflicting duplicate usage eventId/);
  });

  it("rejects malformed/negative inputs fail-closed and never touches .agent-flow/ ledgers", () => {
    const dir = makeTempDir();
    const afLedgerDir = join(dir, ".agent-flow");
    mkdirSync(afLedgerDir, { recursive: true });
    const sentinel = join(afLedgerDir, "ledger.jsonl");
    writeFileSync(sentinel, '{"sentinel":true}\n', "utf8");

    expect(() => usdToNanodollars(-0.01)).toThrow();
    expect(() => usdToNanodollars(Number.NaN)).toThrow();
    expect(() => usdToNanodollars(Number.POSITIVE_INFINITY)).toThrow();
    expect(() =>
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
    ).toThrow();
    expect(() =>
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
    ).toThrow();

    aggregateUsageBreakdown(
      [
        {
          eventId: "pure-check",
          sessionId: "s-pure",
          botId: "bot-1",
          routineId: "routine-1",
          triggerKind: "polling",
          intervalMs: 5 * 60 * 1000,
          outcome: "noop",
          inputTokens: 100,
          outputTokens: 10,
          costNanodollars: 1_000_000,
          ts: isoAtMinute(0),
        },
      ],
      { groupBy: "bot" },
    );

    expect(readdirSync(afLedgerDir)).toEqual(["ledger.jsonl"]);
    expect(readFileSync(sentinel, "utf8")).toBe('{"sentinel":true}\n');
  });
});
