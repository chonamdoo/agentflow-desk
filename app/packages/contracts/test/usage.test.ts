import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  HeadroomEligibility,
  HeadroomQueryMode,
  HeadroomReason,
  HeadroomState,
  LimitingWindowSummary,
  ModelPrice,
  NewTaskHeadroom,
  NewTaskHeadroomQuery,
  NewTaskHeadroomSelection,
  ProviderHeadroomCandidate,
  RateLimitObservationSource,
  RateLimitsResponse,
  RateLimitWindow,
  RateLimitWindowStatus,
  SessionUsage,
  UsageBudget,
  UsageEntry,
  UsageQuery,
  UsageSettings,
  UsageValidity,
} from "../src";
import usageHeadroomFixture from "./fixtures/usage_headroom.json";

const totals = {
  inputTokens: 10,
  outputTokens: 20,
  cacheReadTokens: 300,
  cacheWriteTokens: 40,
  reasoningTokens: 5,
  displayOutputTokens: 20,
  totalTokens: 370,
  unknownTokenTurns: 0,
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
        displayOutputTokens: 0,
        totalTokens: 0,
        unknownTokenTurns: 0,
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
        displayOutputTokens: 0,
        totalTokens: 0,
        unknownTokenTurns: 0,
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
        displayOutputTokens: 10_000,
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
    expect(parsedPositive.contextUsage?.compaction.idle).toBeUndefined();

    const idleWire = {
      owner: "user",
      source: "user_idle_setting",
      minUsedPercent: 50,
      minUsedTokens: 100_000,
      cacheLifetimeMs: 3_600_000,
      wouldTrigger: false,
      blockedReason: "cache_alive",
      idleCompactCount: 1,
    };
    const withIdle = (idle: unknown) => ({
      ...observedPositiveWire,
      contextUsage: {
        ...observedPositiveWire.contextUsage,
        compaction: { ...observedPositiveWire.contextUsage.compaction, idle },
      },
    });
    expect(SessionUsage.parse(withIdle(idleWire)).contextUsage?.compaction.idle).toEqual(idleWire);
    expect(SessionUsage.safeParse(withIdle({ ...idleWire, minUsedPercent: 39 })).success).toBe(
      false,
    );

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

  it("matches shared Rust usage_headroom.json fixture for all valid and invalid cases", () => {
    const rustFixturePath = resolve(
      import.meta.dirname,
      "../../../../server-rs/crates/af-protocol/tests/fixtures/usage_headroom.json",
    );
    if (existsSync(rustFixturePath)) {
      const rustFixture = JSON.parse(readFileSync(rustFixturePath, "utf8"));
      expect(usageHeadroomFixture).toEqual(rustFixture);
    }

    expect(usageHeadroomFixture.validLimitingWindowSummaries.length).toBeGreaterThan(0);
    for (const item of usageHeadroomFixture.validLimitingWindowSummaries) {
      const parsed = LimitingWindowSummary.parse(item.value);
      expect(parsed, item.name).toEqual(item.value);
    }

    expect(usageHeadroomFixture.invalidLimitingWindowSummaries.length).toBeGreaterThan(0);
    for (const item of usageHeadroomFixture.invalidLimitingWindowSummaries) {
      expect(LimitingWindowSummary.safeParse(item.value).success, item.name).toBe(false);
    }

    expect(usageHeadroomFixture.validHeadrooms.length).toBeGreaterThan(0);
    for (const item of usageHeadroomFixture.validHeadrooms) {
      const parsed = NewTaskHeadroom.parse(item.value);
      expect(parsed, item.name).toEqual(item.value);
    }

    expect(usageHeadroomFixture.invalidHeadrooms.length).toBeGreaterThan(0);
    for (const item of usageHeadroomFixture.invalidHeadrooms) {
      expect(NewTaskHeadroom.safeParse(item.value).success, item.name).toBe(false);
    }

    expect(usageHeadroomFixture.validHeadroomSelections.length).toBeGreaterThan(0);
    for (const item of usageHeadroomFixture.validHeadroomSelections) {
      const parsed = NewTaskHeadroomSelection.parse(item.value);
      expect(parsed, item.name).toEqual(item.value);
    }

    expect(usageHeadroomFixture.invalidHeadroomSelections.length).toBeGreaterThan(0);
    for (const item of usageHeadroomFixture.invalidHeadroomSelections) {
      expect(NewTaskHeadroomSelection.safeParse(item.value).success, item.name).toBe(false);
    }
  });

  it("preserves fractional percents and distinguishes measured 0 from unmeasured null", () => {
    for (const percent of [0, 0.4, 10.25, 99.6, 100]) {
      const summary = LimitingWindowSummary.parse({
        limitingWindowId: "weekly",
        limitingRemainingPercent: percent,
        limitingResetsAt: "2026-12-25T09:00:00Z",
        limitingUsedPercentAt: "2026-12-22T09:59:45Z",
        earliestResetsAt: "2026-12-22T15:00:00Z",
        authGeneration: 2,
      });
      expect(summary.limitingRemainingPercent).toBe(percent);
    }

    const unmeasured = LimitingWindowSummary.parse({
      limitingWindowId: null,
      limitingRemainingPercent: null,
      limitingResetsAt: null,
      limitingUsedPercentAt: null,
      earliestResetsAt: null,
      authGeneration: null,
    });
    expect(unmeasured.limitingRemainingPercent).toBeNull();
    expect(
      LimitingWindowSummary.safeParse({
        limitingWindowId: "5h",
        limitingRemainingPercent: Number.NaN,
        limitingResetsAt: null,
        limitingUsedPercentAt: null,
        earliestResetsAt: null,
        authGeneration: 1,
      }).success,
    ).toBe(false);
    expect(
      LimitingWindowSummary.safeParse({
        limitingWindowId: "5h",
        limitingRemainingPercent: Number.POSITIVE_INFINITY,
        limitingResetsAt: null,
        limitingUsedPercentAt: null,
        earliestResetsAt: null,
        authGeneration: 1,
      }).success,
    ).toBe(false);
  });

  it("validates closed headroom enums, query params, and candidate invariants", () => {
    expect(RateLimitWindowStatus.options).toEqual([
      "ok",
      "warning",
      "limited",
      "restricted",
      "stale",
      "expired",
      "unknown",
    ]);
    expect(RateLimitWindowStatus.safeParse("throttled").success).toBe(false);
    expect(RateLimitObservationSource.options).toEqual([
      "official_cli",
      "rate_limit_header",
      "synthetic",
      "legacy_unverified",
    ]);
    expect(UsageValidity.options).toEqual(["fresh", "stale", "expired", "unavailable"]);
    expect(HeadroomEligibility.options).toEqual(["eligible", "unknown", "blocked"]);
    expect(HeadroomState.options).toEqual([
      "recommended",
      "insufficient_data",
      "tie",
      "unavailable",
    ]);
    expect(HeadroomQueryMode.options).toEqual(["new_task"]);
    expect(HeadroomReason.options).toHaveLength(17);
    expect(HeadroomReason.parse("account_selection_required")).toBe("account_selection_required");
    expect(HeadroomReason.safeParse("auto_switch").success).toBe(false);

    expect(NewTaskHeadroomQuery.parse({})).toEqual({});
    expect(NewTaskHeadroomQuery.parse({ headroom: "new_task", projectId: "proj-1" })).toEqual({
      headroom: "new_task",
      projectId: "proj-1",
    });
    expect(NewTaskHeadroomQuery.safeParse({ headroom: "session" }).success).toBe(false);
    expect(NewTaskHeadroomQuery.safeParse({ projectId: "   " }).success).toBe(false);

    expect(
      ProviderHeadroomCandidate.safeParse({
        provider: "codex",
        eligibility: "eligible",
        reason: "manual_only",
        limitingWindowId: "weekly",
        limitingRemainingPercent: 60,
        limitingResetsAt: "2026-12-25T09:00:00Z",
        limitingUsedPercentAt: "2026-12-22T09:59:45Z",
        earliestResetsAt: "2026-12-22T14:00:00Z",
        authGeneration: 2,
        validity: "fresh",
      }).success,
    ).toBe(false);
    expect(
      ProviderHeadroomCandidate.safeParse({
        provider: "codex",
        eligibility: "eligible",
        reason: null,
        limitingWindowId: "weekly",
        limitingRemainingPercent: 60,
        limitingResetsAt: "2026-12-25T09:00:00Z",
        limitingUsedPercentAt: "2026-12-22T09:59:45Z",
        earliestResetsAt: "2026-12-22T14:00:00Z",
        authGeneration: null,
        validity: "fresh",
      }).success,
    ).toBe(false);
    expect(
      ProviderHeadroomCandidate.safeParse({
        provider: "codex",
        eligibility: "eligible",
        reason: null,
        limitingWindowId: "weekly",
        limitingRemainingPercent: 60,
        limitingResetsAt: "2026-12-25T09:00:00Z",
        limitingUsedPercentAt: "2026-12-22T09:59:45Z",
        earliestResetsAt: "2026-12-22T14:00:00Z",
        authGeneration: 0,
        validity: "fresh",
      }).success,
    ).toBe(false);
    expect(
      ProviderHeadroomCandidate.safeParse({
        provider: "agy",
        eligibility: "blocked",
        reason: null,
        limitingWindowId: null,
        limitingRemainingPercent: null,
        limitingResetsAt: null,
        limitingUsedPercentAt: null,
        earliestResetsAt: null,
        authGeneration: 1,
        validity: "unavailable",
      }).success,
    ).toBe(false);
    expect(
      ProviderHeadroomCandidate.safeParse({
        provider: "agy",
        eligibility: "blocked",
        reason: "usage_stale",
        limitingWindowId: null,
        limitingRemainingPercent: null,
        limitingResetsAt: null,
        limitingUsedPercentAt: null,
        earliestResetsAt: null,
        authGeneration: -1,
        validity: "stale",
      }).success,
    ).toBe(false);
  });

  it("parses legacy and extended RateLimitWindow and RateLimitsResponse payloads", () => {
    for (const status of ["ok", "warning", "limited"] as const) {
      const parsed = RateLimitWindow.parse({
        provider: "codex",
        accountId: "acct-1",
        windowId: "5h",
        label: "5-hour",
        status,
        usedPercent: 35.5,
        usedPercentAt: "2026-12-22T09:59:45Z",
        resetsAt: "2026-12-22T15:00:00Z",
        observedAt: "2026-12-22T10:00:00Z",
        stale: false,
        authGeneration: 2,
        observationSource: "official_cli",
      });
      expect(parsed.status).toBe(status);
    }

    const withMinutes = RateLimitWindow.parse({
      provider: "codex",
      accountId: "acct-1",
      windowId: "5h",
      label: "5-hour",
      status: "ok",
      usedPercent: 20,
      usedPercentAt: "2026-12-22T09:59:45Z",
      resetsAt: "2026-12-22T15:00:00Z",
      windowMinutes: 300,
      observedAt: "2026-12-22T10:00:00Z",
      stale: false,
    });
    expect(withMinutes.windowMinutes).toBe(300);
    const withNullMinutes = RateLimitWindow.parse({ ...withMinutes, windowMinutes: null });
    expect(withNullMinutes.windowMinutes).toBeNull();
    expect(RateLimitWindow.safeParse({ ...withMinutes, windowMinutes: 0 }).success).toBe(false);
    expect(RateLimitWindow.safeParse({ ...withMinutes, windowMinutes: -5 }).success).toBe(false);
    expect(RateLimitWindow.safeParse({ ...withMinutes, windowMinutes: 1.5 }).success).toBe(false);

    const legacyResponse = RateLimitsResponse.parse({
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "codex",
            accountId: "default:codex",
            displayName: "Codex",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 65,
            observedAt: "2026-12-22T10:00:00Z",
            resetsAt: "2026-12-25T09:00:00Z",
            windowId: "weekly",
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { codex: "subscription" },
    });
    expect(legacyResponse.headroom).toBeUndefined();
    expect(legacyResponse.summary?.entries[0]?.limitingRemainingPercent).toBeUndefined();

    const extendedResponse = RateLimitsResponse.parse({
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "codex",
            accountId: "acct-1",
            displayName: "Codex",
            accountLabel: "Work",
            source: "account",
            state: "available",
            remainingPercent: 65,
            observedAt: "2026-12-22T10:00:00Z",
            resetsAt: "2026-12-25T09:00:00Z",
            windowId: "weekly",
            limitingWindowId: "weekly",
            limitingRemainingPercent: 65.25,
            limitingResetsAt: "2026-12-25T09:00:00Z",
            limitingUsedPercentAt: "2026-12-22T09:59:45Z",
            earliestResetsAt: "2026-12-22T15:00:00Z",
            authGeneration: 2,
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { codex: "subscription" },
      headroom: usageHeadroomFixture.validHeadrooms[0]?.value,
    });
    expect(extendedResponse.headroom?.state).toBe("recommended");
    expect(extendedResponse.summary?.entries[0]?.limitingRemainingPercent).toBe(65.25);

    expect(
      RateLimitsResponse.safeParse({
        summary: {
          refreshAfterSeconds: 60,
          entries: [
            {
              provider: "codex",
              accountId: "acct-1",
              displayName: "Codex",
              accountLabel: null,
              source: "account",
              state: "available",
              remainingPercent: null,
              observedAt: "2026-12-22T10:00:00Z",
              resetsAt: null,
              windowId: null,
              limitingWindowId: "weekly",
              limitingRemainingPercent: null,
              limitingResetsAt: null,
              limitingUsedPercentAt: null,
              earliestResetsAt: null,
              authGeneration: 2,
            },
          ],
        },
        windows: [],
        warnPercent: 85,
        billing: {},
      }).success,
    ).toBe(false);
  });

  it("rejects forbidden keys and snake_case keys on NewTaskHeadroomSelection", () => {
    const base = {
      provider: "codex",
      limitingWindowId: "weekly",
      limitingUsedPercentAt: "2026-12-22T09:59:45Z",
      authGeneration: 3,
      evaluatedAt: "2026-12-22T10:00:00Z",
    };
    expect(NewTaskHeadroomSelection.parse(base)).toEqual(base);
    expect(
      NewTaskHeadroomSelection.safeParse({
        ...base,
        autoDowngradeModelOnLimit: true,
      }).success,
    ).toBe(false);
    expect(
      NewTaskHeadroomSelection.safeParse({
        provider: "codex",
        limiting_window_id: "weekly",
        limiting_used_percent_at: "2026-12-22T09:59:45Z",
        auth_generation: 3,
        evaluated_at: "2026-12-22T10:00:00Z",
      }).success,
    ).toBe(false);
  });

  it("accepts all 7 RateLimitWindowStatus values on RateLimitWindow and rejects unknown values", () => {
    const base = {
      provider: "codex",
      windowId: "weekly",
      label: "Weekly",
      usedPercent: null,
      usedPercentAt: null,
      resetsAt: "2026-12-25T09:00:00.000Z",
      observedAt: "2026-12-22T10:00:00.000Z",
      stale: false,
    };
    for (const status of [
      "ok",
      "warning",
      "limited",
      "restricted",
      "stale",
      "expired",
      "unknown",
    ] as const) {
      expect(RateLimitWindow.parse({ ...base, status }).status).toBe(status);
    }
    expect(RateLimitWindow.safeParse({ ...base, status: "error" }).success).toBe(false);
    expect(RateLimitWindow.safeParse({ ...base, status: "bogus" }).success).toBe(false);
  });
});
