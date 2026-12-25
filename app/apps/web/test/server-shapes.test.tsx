import type { UiServerMessage, UsageQuery } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetBotChatProgressStore } from "@/components/bots/bot-chat-progress";
import { createHttpUsageApi, loadProjectSpend } from "@/components/usage/api";
import { ProjectSpendCard } from "@/components/usage/project-spend-card";
import { createMockClient } from "@/lib/api/mock";
import { onLiveEvent, onWorkflowLifecycleEvent, startRealtime } from "@/lib/realtime";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  resetBotChatProgressStore();
});

const totals = {
  inputTokens: 100,
  outputTokens: 10,
  cacheReadTokens: 0,
  cacheWriteTokens: 0,
  reasoningTokens: 0,
  totalTokens: 110,
  costUsd: 0,
  resolvedCostUsd: null,
  costStatus: "unknown",
  usageStatus: "observed",
  estimatedCostUsd: 0,
  unpricedTurns: 1,
  turns: 1,
  sessions: 1,
  cacheHitRate: 0,
};

function report(query: UsageQuery) {
  return {
    query,
    timezone: "UTC",
    days: [query.from, query.to],
    totals,
    previousTotals: { ...totals, costStatus: "no_data", usageStatus: "no_data", turns: 0 },
    series: Object.fromEntries(
      ["model", "provider", "project", "role", "source"].map((key) => [
        key,
        [
          {
            key: "never-seen",
            label: "never-seen",
            costUsd: 0,
            estimatedCostUsd: 0,
            tokens: 110,
            turns: 1,
            sessions: 1,
            dailyCostUsd: [0, 0],
            dailyTokens: [0, 110],
          },
        ],
      ]),
    ),
    topSessions: [],
    automations: {
      manualCostUsd: 0,
      automationCostUsd: 0,
      factoryCostUsd: 0,
      byAutomation: [],
    },
    averages: { perSessionUsd: null, perMergedPrUsd: null, mergedPrs: 0 },
    billing: { "never-seen": "unknown" },
  };
}

function budget(id: string, projectId: string | null) {
  return {
    budget: { id, projectId, period: "daily", limitUsd: 25, warnAtPercent: 80, enabled: true },
    periodStart: "2026-12-23",
    spentUsd: 0,
    percent: 0,
    state: "ok",
    costStatus: "unknown",
  };
}

describe("project spend", () => {
  it("reads only what the server answers and never turns an unknown cost into $0", async () => {
    const asked: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://127.0.0.1");
      asked.push(url.pathname);
      const query = Object.fromEntries(url.searchParams) as unknown as UsageQuery;
      const { tzOffsetMinutes: _, ...rest } = query;
      return Response.json(
        url.pathname === "/api/usage/budgets"
          ? { budgets: [budget("mine", "p-1"), budget("other", "p-2"), budget("all", null)] }
          : report(rest),
      );
    });
    const spend = await loadProjectSpend(createHttpUsageApi("http://127.0.0.1"), "p-1");
    expect(new Set(asked)).toEqual(new Set(["/api/usage/report", "/api/usage/budgets"]));
    expect(spend.budgets.map((b) => b.budget.id)).toEqual(["mine"]);

    const client = Object.assign(createMockClient(), { kind: "http" as const });
    renderWithClient(<ProjectSpendCard projectId="p-1" />, client, { withRouter: true });
    const card = await screen.findByTestId("project-spend");
    expect(card.textContent).toContain("TodayUnpriced7 daysUnpricedThis monthUnpriced");
    expect(card.textContent).toContain("Unpriced / $25");
    expect(card.textContent).not.toContain("$0");
  });
});

describe("events the server sends", () => {
  it("passes on created workflow runs and bot approvals and refetches provider views", async () => {
    const client = createMockClient();
    let send: (message: UiServerMessage) => void = () => {};
    const subscribe = vi.spyOn(client, "subscribe").mockImplementation((_seq, onMessage) => {
      send = onMessage;
      return () => {};
    });
    const queryClient = new QueryClient();
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    const runs: unknown[] = [];
    const off = onWorkflowLifecycleEvent((event) => runs.push(event));
    const live: unknown[] = [];
    const offLive = onLiveEvent((env) => live.push({ type: env.type, payload: env.payload }));
    const stop = startRealtime(client, queryClient);
    const emit = (seq: number, type: string, payload: object) =>
      send({
        type: "events",
        events: [{ seq, sessionId: null, type, payload, ts: "2026-12-23T04:00:00.000Z" }],
      });
    const keys = () => invalidate.mock.calls.map(([filter]) => JSON.stringify(filter?.queryKey));
    try {
      await vi.waitFor(() => expect(subscribe).toHaveBeenCalled());
      emit(1, "workflow.run.created", {
        workflowRunId: "wfr_1",
        botId: "bot-a",
        workflowId: "wf",
        status: "PENDING",
      });
      expect(runs).toEqual([
        { type: "workflow.run.created", workflowRunId: "wfr_1", botId: "bot-a" },
      ]);
      invalidate.mockClear();
      emit(2, "providers.updated", {
        provider: "never-seen",
        status: "updated",
        modelCount: null,
        fetchedAt: null,
        reason: "account_changed",
      });
      expect(keys()).toEqual([
        '["snapshot"]',
        '["setup"]',
        '["provider-accounts"]',
        '["usage","limits"]',
      ]);
      const approval = { approvalId: "a", botId: "bot-a", runId: "r" };
      emit(3, "bot.approval.created", { ...approval, actionId: "act" });
      emit(4, "bot.approval.denied", approval);
      emit(5, "bot.approval.consumed", { ...approval, actionId: "act", callId: "call" });
      emit(6, "bot_run.needs_you.cancelled", {
        botId: "bot-a",
        runId: "r-stopped",
        actor: "owner",
      });
      expect(live).toMatchObject([
        { type: "bot.approval_created", payload: approval },
        { type: "bot.approval_resolved", payload: { ...approval, status: "denied" } },
        { type: "bot.approval_resolved", payload: { ...approval, status: "consumed" } },
        {
          type: "bot.approval_resolved",
          payload: {
            approvalId: "needs_you:r-stopped",
            botId: "bot-a",
            runId: "r-stopped",
            status: "void",
            resolvedBy: "owner",
          },
        },
      ]);
    } finally {
      stop();
      off();
      offLive();
    }
  });
});
