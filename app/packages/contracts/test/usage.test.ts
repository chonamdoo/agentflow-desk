import { describe, expect, it } from "vitest";
import {
  ModelPrice,
  RateLimitWindow,
  SessionUsage,
  UsageBudget,
  UsageEntry,
  UsageQuery,
  UsageSettings,
} from "../src";

const totals = {
  inputTokens: 10,
  outputTokens: 20,
  cacheReadTokens: 300,
  cacheWriteTokens: 40,
  reasoningTokens: 5,
  costUsd: 0.12,
  estimatedCostUsd: 0,
  unpricedTurns: 0,
  turns: 1,
  sessions: 1,
  cacheHitRate: 0.86,
};

describe("usage contracts", () => {
  it("fills settings defaults", () => {
    expect(UsageSettings.parse({})).toEqual({
      prices: [],
      budgets: [],
      rateLimitWarnPercent: 85,
      timezone: null,
    });
    expect(
      UsageBudget.parse({ id: "b1", projectId: null, period: "daily", limitUsd: 5 }),
    ).toMatchObject({ warnAtPercent: 80, enabled: true });
    expect(
      UsageBudget.safeParse({ id: "b", projectId: null, period: "daily", limitUsd: 0 }).success,
    ).toBe(false);
  });

  it("round-trips ledger rows, prices, limits and session usage", () => {
    const entry = {
      sessionId: "s1",
      turnId: "t1",
      projectId: null,
      provider: "claude",
      model: "claude-sonnet-4-5",
      role: "agent",
      source: "user",
      automationId: null,
      inputTokens: 1,
      outputTokens: 2,
      cacheReadTokens: 3,
      cacheWriteTokens: 4,
      reasoningTokens: 0,
      reportedCostUsd: 0.01,
      costUsd: 0.01,
      costSource: "reported",
      ts: "2026-11-07T10:00:00.000Z",
    };
    expect(UsageEntry.parse(entry)).toEqual(entry);
    const price = {
      provider: "codex",
      model: "gpt-5.2",
      inputPerMTok: 1.75,
      outputPerMTok: 14,
      cacheReadPerMTok: 0.175,
      cacheWritePerMTok: 0,
      asOf: "2026-11-07",
    };
    expect(ModelPrice.parse(price)).toEqual(price);
    const window = {
      provider: "claude",
      windowId: "5h",
      label: "5-hour",
      status: "warning",
      usedPercent: 91,
      usedPercentAt: "2026-11-07T09:30:00.000Z",
      resetsAt: "2026-11-07T12:00:00.000Z",
      observedAt: "2026-11-07T10:00:00.000Z",
      stale: false,
    };
    expect(RateLimitWindow.parse(window)).toEqual(window);
    // A status-only reading: no percentage, so no time for one.
    const statusOnly = { ...window, status: "ok", usedPercent: null, usedPercentAt: null };
    expect(RateLimitWindow.parse(statusOnly)).toEqual(statusOnly);
    const subagent = {
      itemId: "toolu_1",
      costUsd: 0.0421,
      costSource: "estimated",
      models: [
        {
          model: "claude-haiku-5-5",
          label: "Haiku 5.5",
          inputTokens: 12,
          outputTokens: 900,
          cacheReadTokens: 410_000,
          cacheWriteTokens: 38_000,
          reasoningTokens: 0,
          costUsd: 0.0421,
          costSource: "estimated",
        },
      ],
    };
    const session = {
      sessionId: "s1",
      totals,
      billing: "subscription",
      turns: [],
      subagents: [subagent],
    };
    expect(SessionUsage.parse(session)).toEqual(session);
    // A response from before subagent costs reads as having none.
    const { subagents: _none, ...older } = session;
    expect(SessionUsage.parse(older).subagents).toEqual([]);
  });

  it("validates report queries", () => {
    expect(UsageQuery.safeParse({ from: "2026-11-01", to: "2026-11-07" }).success).toBe(true);
    expect(UsageQuery.safeParse({ from: "yesterday", to: "2026-11-07" }).success).toBe(false);
  });

  it("parses live Rust GET /api/usage/sessions/:id payloads for unknown, observed 0, and observed > 0", () => {
    const unknownWire = {
      sessionId: "2d090a59-afb4-4f72-b2b4-348c73a7c82e",
      totals: {
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 0,
        costUsd: 0,
        resolvedCostUsd: null,
        costStatus: "no_data",
        usageStatus: "no_data",
        estimatedCostUsd: 0,
        unpricedTurns: 0,
        turns: 0,
        sessions: 0,
        cacheHitRate: null,
      },
      turns: 0,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "unknown",
        usedTokens: null,
        remainingTokens: null,
        contextWindowTokens: 200_000,
        usedPercent: null,
        compaction: {
          owner: "provider",
          source: "provider_default",
          inheritedFrom: "provider",
          thresholdPercent: null,
          thresholdTokens: null,
          wouldTrigger: null,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
        },
      },
    };
    const parsedUnknown = SessionUsage.parse(unknownWire);
    expect(parsedUnknown.billing).toBe("unknown");
    expect(parsedUnknown.turns).toEqual([]);
    expect(parsedUnknown.totals.usageStatus).toBe("no_data");
    expect(parsedUnknown.contextUsage?.usageStatus).toBe("unknown");
    expect(parsedUnknown.contextUsage?.usedTokens).toBeNull();
    expect(parsedUnknown.contextUsage?.contextWindowTokens).toBe(200_000);

    const observedZeroWire = {
      sessionId: "4ae29656-322c-4c3d-9475-c2dfcaecf196",
      totals: {
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 0,
        costUsd: 0,
        resolvedCostUsd: 0,
        costStatus: "reported",
        usageStatus: "observed",
        estimatedCostUsd: 0,
        unpricedTurns: 0,
        turns: 1,
        sessions: 1,
        cacheHitRate: null,
      },
      turns: 1,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "observed",
        usedTokens: 0,
        remainingTokens: 200_000,
        contextWindowTokens: 200_000,
        usedPercent: 0,
        compaction: {
          owner: "provider",
          source: "provider_default",
          inheritedFrom: "provider",
          thresholdPercent: null,
          thresholdTokens: null,
          wouldTrigger: null,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
        },
      },
    };
    const parsedZero = SessionUsage.parse(observedZeroWire);
    expect(parsedZero.totals.turns).toBe(1);
    expect(parsedZero.totals.usageStatus).toBe("observed");
    expect(parsedZero.contextUsage?.usageStatus).toBe("observed");
    expect(parsedZero.contextUsage?.usedTokens).toBe(0);
    expect(parsedZero.contextUsage?.usedPercent).toBe(0);

    const observedPositiveWire = {
      ...observedZeroWire,
      totals: {
        ...observedZeroWire.totals,
        inputTokens: 140_000,
        outputTokens: 10_000,
        totalTokens: 150_000,
        costUsd: 0.85,
        resolvedCostUsd: 0.85,
        costStatus: "estimated",
        estimatedCostUsd: 0.85,
        turns: 2,
      },
      turns: 2,
      latestTurnContextTokens: 150_000,
      contextUsage: {
        model: "claude-opus-4-6",
        usageStatus: "observed",
        usedTokens: 150_000,
        remainingTokens: 50_000,
        contextWindowTokens: 200_000,
        usedPercent: 75,
        compaction: {
          owner: "user",
          source: "user_setting",
          inheritedFrom: "global",
          thresholdPercent: 70,
          thresholdTokens: 140_000,
          wouldTrigger: true,
          autoCompactCount: 1,
          manualCompactCount: 0,
          totalCompactCount: 1,
        },
      },
    };
    const parsedPositive = SessionUsage.parse(observedPositiveWire);
    expect(parsedPositive.latestTurnContextTokens).toBe(150_000);
    expect(parsedPositive.contextUsage?.usedTokens).toBe(150_000);
    expect(parsedPositive.contextUsage?.compaction.wouldTrigger).toBe(true);

    const botDeskWindowWire = {
      ...observedPositiveWire,
      sessionId: "bot:assistant-1",
      contextUsage: {
        ...observedPositiveWire.contextUsage,
        compaction: {
          owner: "desk",
          source: "desk_bot_window",
          inheritedFrom: null,
          thresholdPercent: null,
          thresholdTokens: null,
          wouldTrigger: null,
          recentMessagesWindow: 20,
          scope: "conversation",
          conversationId: "conv-assistant-1",
          autoCompactCount: 3,
          manualCompactCount: 0,
          totalCompactCount: 3,
          deskCompactCount: 2,
          providerCompactCount: 1,
          countStatus: "exact",
        },
      },
    };
    const parsedBotWindow = SessionUsage.parse(botDeskWindowWire);
    expect(parsedBotWindow.contextUsage?.compaction.owner).toBe("desk");
    expect(parsedBotWindow.contextUsage?.compaction.source).toBe("desk_bot_window");
    expect(parsedBotWindow.contextUsage?.compaction.thresholdPercent).toBeNull();
    expect(parsedBotWindow.contextUsage?.compaction.recentMessagesWindow).toBe(20);
    expect(parsedBotWindow.contextUsage?.compaction.deskCompactCount).toBe(2);
    expect(parsedBotWindow.contextUsage?.compaction.providerCompactCount).toBe(1);
    expect(parsedBotWindow.contextUsage?.compaction.countStatus).toBe("exact");

    const botDeskThresholdWire = {
      ...botDeskWindowWire,
      contextUsage: {
        ...botDeskWindowWire.contextUsage,
        compaction: {
          ...botDeskWindowWire.contextUsage.compaction,
          source: "desk_bot_threshold",
          thresholdPercent: 75,
          thresholdTokens: 150_000,
          wouldTrigger: true,
          countStatus: "partial",
        },
      },
    };
    const parsedBotThreshold = SessionUsage.parse(botDeskThresholdWire);
    expect(parsedBotThreshold.contextUsage?.compaction.source).toBe("desk_bot_threshold");
    expect(parsedBotThreshold.contextUsage?.compaction.thresholdPercent).toBe(75);
    expect(parsedBotThreshold.contextUsage?.compaction.countStatus).toBe("partial");
  });

  it("rejects malformed or contradictory session usage wire payloads", () => {
    const validBase = {
      sessionId: "s1",
      totals,
      turns: 1,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "observed",
        usedTokens: 0,
        remainingTokens: 200_000,
        contextWindowTokens: 200_000,
        usedPercent: 0,
        compaction: {
          owner: "provider",
          source: "provider_default",
          inheritedFrom: "provider",
          thresholdPercent: null,
          thresholdTokens: null,
          wouldTrigger: null,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
        },
      },
    };
    expect(SessionUsage.safeParse({ ...validBase, turns: -1 }).success).toBe(false);
    expect(SessionUsage.safeParse({ ...validBase, turns: "1" }).success).toBe(false);
    expect(SessionUsage.safeParse({ ...validBase, billing: "invalid" }).success).toBe(false);
    expect(
      SessionUsage.safeParse({
        ...validBase,
        contextUsage: { ...validBase.contextUsage, usageStatus: "bogus" },
      }).success,
    ).toBe(false);
    expect(
      SessionUsage.safeParse({
        ...validBase,
        contextUsage: { ...validBase.contextUsage, usageStatus: "unknown", usedTokens: 0 },
      }).success,
    ).toBe(false);
    expect(
      SessionUsage.safeParse({
        ...validBase,
        contextUsage: { ...validBase.contextUsage, usageStatus: "observed", usedTokens: null },
      }).success,
    ).toBe(false);
    expect(
      SessionUsage.safeParse({
        ...validBase,
        contextUsage: {
          ...validBase.contextUsage,
          compaction: { ...validBase.contextUsage.compaction, owner: "bogus" },
        },
      }).success,
    ).toBe(false);
  });

  it("validates UsageQuery optional tzOffsetMinutes within [-840, 840]", () => {
    expect(
      UsageQuery.parse({ from: "2026-12-15", to: "2026-12-15", tzOffsetMinutes: 540 }),
    ).toMatchObject({ from: "2026-12-15", to: "2026-12-15", tzOffsetMinutes: 540 });
    expect(
      UsageQuery.parse({ from: "2026-12-15", to: "2026-12-15", tzOffsetMinutes: -840 })
        .tzOffsetMinutes,
    ).toBe(-840);
    expect(
      UsageQuery.parse({ from: "2026-12-15", to: "2026-12-15" }).tzOffsetMinutes,
    ).toBeUndefined();
    expect(
      UsageQuery.safeParse({ from: "2026-12-15", to: "2026-12-15", tzOffsetMinutes: 841 }).success,
    ).toBe(false);
    expect(
      UsageQuery.safeParse({ from: "2026-12-15", to: "2026-12-15", tzOffsetMinutes: -841 }).success,
    ).toBe(false);
    expect(
      UsageQuery.safeParse({ from: "2026-12-15", to: "2026-12-15", tzOffsetMinutes: 540.5 })
        .success,
    ).toBe(false);
  });
});
