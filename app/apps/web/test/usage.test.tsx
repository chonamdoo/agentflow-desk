import { RateLimitsResponse, type RateLimitWindow, type SubagentCost } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { AfRunBreakdownCard } from "@/components/usage/af-run-breakdown";
import { normalizeRateLimitsResponse } from "@/components/usage/api";
import { DailyChart } from "@/components/usage/daily-chart";
import { nullableCostText, remainingLimit } from "@/components/usage/format";
import { mockBreakdown, mockReport } from "@/components/usage/mock-data";
import { RateLimitMeters } from "@/components/usage/rate-limits";
import { costIsCurrent } from "@/components/usage/subagent-cost";
import { UsageTotals } from "@/components/usage/totals";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey, useSnapshot } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function SnapshotStatusProbe() {
  const snapshot = useSnapshot();
  return <span data-testid="snapshot-status">{snapshot.status}</span>;
}

describe("usage formatting", () => {
  describe("whether a subagent's cost priced what its card shows", () => {
    const tokens = {
      inputTokens: 1_200,
      outputTokens: 300,
      cacheReadTokens: 40_000,
      cacheWriteTokens: 15_000,
    };
    /** What the server returns for `usage` priced at `models` (one per entry, in order). */
    const pricedAs = (
      models: { model: string; costUsd?: number; reported?: boolean; tokens?: object }[],
    ): SubagentCost => ({
      itemId: "a1",
      costUsd: 0.1,
      costSource: "estimated",
      models: models.map((m) => ({
        ...tokens,
        reasoningTokens: 0,
        ...m.tokens,
        model: m.model,
        costUsd: m.costUsd ?? 0.05,
        costSource: m.reported ? "reported" : "estimated",
      })),
    });
    const haiku = { model: "claude-haiku-5-5", ...tokens };

    it("sees changed token counts, models, allocations and reported costs", () => {
      const priced = pricedAs([{ model: "claude-haiku-5-5" }]);
      expect(costIsCurrent(undefined, [haiku])).toBe(false);
      expect(costIsCurrent(priced, [{ ...haiku, outputTokens: 900 }])).toBe(false);
      expect(costIsCurrent(priced, [{ ...haiku, reasoningTokens: 40 }])).toBe(false);
      // The same totals, but another model.
      expect(costIsCurrent(priced, [{ ...haiku, model: "claude-opus-5-5" }])).toBe(false);
      // The provider now reports a cost for the same tokens.
      expect(costIsCurrent(priced, [{ ...haiku, costUsd: 1.5 }])).toBe(false);
      expect(
        costIsCurrent(pricedAs([{ model: "x", costUsd: 1.5, reported: true }]), [
          { ...haiku, model: "x", costUsd: 2 },
        ]),
      ).toBe(false);
      // The same totals moved between two models.
      const half = {
        inputTokens: 600,
        outputTokens: 150,
        cacheReadTokens: 20_000,
        cacheWriteTokens: 7_500,
      };
      const split = pricedAs([
        { model: "claude-haiku-5-5", tokens: half },
        { model: "claude-opus-5-5", tokens: half },
      ]);
      const moved = [
        { model: "claude-haiku-5-5", ...half, outputTokens: 50 },
        { model: "claude-opus-5-5", ...half, outputTokens: 250 },
      ];
      expect(costIsCurrent(split, moved)).toBe(false);
      // A model added.
      expect(costIsCurrent(priced, [haiku, { ...haiku, model: "claude-opus-5-5" }])).toBe(false);
    });
  });
});

describe("usage components", () => {
  // #193: Claude often reports a window's status and reset time without a percentage.

  it("normalizes expired, stale, restricted, unknown status and invalid accountId windows before parsing and rendering", () => {
    const now = new Date().toISOString();
    const resetsAt = new Date(Date.now() + 3_600_000).toISOString();
    const raw = {
      windows: [
        {
          provider: "claude",
          accountId: "",
          windowId: "5h",
          label: "5-hour window",
          status: "expired",
          usedPercent: 42,
          usedPercentAt: now,
          resetsAt,
          observedAt: now,
          stale: false,
        },
        {
          provider: "codex",
          accountId: "a".repeat(81),
          windowId: "weekly",
          label: "Weekly",
          status: "restricted",
          usedPercent: null,
          usedPercentAt: null,
          resetsAt,
          observedAt: now,
          stale: false,
        },
        {
          provider: "claude",
          accountId: "acct-stale",
          windowId: "weekly",
          label: "Weekly (stale)",
          status: "stale",
          usedPercent: 18,
          usedPercentAt: now,
          resetsAt,
          observedAt: now,
          stale: false,
        },
        {
          provider: "codex",
          accountId: "acct-other",
          windowId: "daily",
          label: "Daily",
          status: "unexpected_future_state",
          usedPercent: 12,
          usedPercentAt: now,
          resetsAt,
          observedAt: now,
          stale: false,
        },
      ],
      warnPercent: 85,
      billing: { claude: "subscription", codex: "subscription" },
    };

    const parsed = RateLimitsResponse.parse(normalizeRateLimitsResponse(raw));
    expect(parsed.windows[0]?.status).toBe("expired");
    expect(parsed.windows[0]?.stale).toBe(true);
    expect(parsed.windows[0]?.accountId).toBeUndefined();
    expect(parsed.windows[1]?.status).toBe("restricted");
    expect(parsed.windows[1]?.accountId).toBeUndefined();
    expect(parsed.windows[2]?.status).toBe("stale");
    expect(parsed.windows[2]?.stale).toBe(true);
    expect(parsed.windows[2]?.accountId).toBe("acct-stale");
    expect(parsed.windows[3]?.status).toBe("unknown");
    expect(parsed.windows[3]?.stale).toBe(false);

    renderWithClient(<RateLimitMeters data={parsed} />);
    expect(screen.getAllByTestId("limit-window")).toHaveLength(4);
    expect(screen.getByText("Expired")).toBeTruthy();
    expect(screen.getByText("Awaiting new reading")).toBeTruthy();
    expect(screen.queryByText("아직 값이 없어요")).toBeNull();
    expect(screen.queryByText("42%")).toBeNull();
    expect(screen.getByText("88% left")).toBeTruthy();
    expect(screen.getAllByRole("progressbar")).toHaveLength(1);
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("88");
    expect(screen.getByRole("progressbar").getAttribute("style")).toBeNull();
    const restrictedCard = screen
      .getAllByTestId("limit-window")
      .find((el) => el.textContent?.includes("Limit reached"));
    expect(restrictedCard?.getAttribute("data-tone")).toBe("limited");
  });

  it("shows what is left and the time to reset, and turns red only at the limit", () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-27T00:00:00Z"));
    useLocaleStore.getState().setLanguage("ko");
    try {
      const at = "2026-12-26T23:57:00.000Z";
      const window = (over: Partial<RateLimitWindow>): RateLimitWindow => ({
        provider: "never-seen",
        windowId: "weekly",
        label: "Weekly",
        status: "warning",
        usedPercent: 38,
        usedPercentAt: at,
        resetsAt: "2026-12-27T07:41:00.000Z",
        observedAt: at,
        stale: false,
        ...over,
      });
      renderWithClient(
        <RateLimitMeters
          data={{
            windows: [
              window({}),
              window({ windowId: "5h", usedPercent: 100, resetsAt: "2026-12-29T11:00:00.000Z" }),
            ],
            warnPercent: 30,
            billing: {},
          }}
        />,
      );
      const [open, reached] = screen.getAllByTestId("limit-window");
      expect(open?.textContent).toBe("이번 주 · 62% 남음 · 7시간 41분 뒤 초기화3분 전 기준");
      expect(open?.dataset.tone).toBe("ok");
      expect(reached?.textContent).toBe("5시간 · 0% 남음 · 2일 11시간 뒤 초기화3분 전 기준");
      expect(reached?.dataset.tone).toBe("limited");
      const [openBar, reachedBar] = screen.getAllByRole("progressbar");
      expect(openBar?.getAttribute("style")).toBeNull();
      expect(openBar?.getAttribute("data-tone")).toBeNull();
      expect(openBar?.getAttribute("data-empty")).toBeNull();
      expect(reachedBar?.getAttribute("style")).toContain("--failed");
      expect(reachedBar?.getAttribute("data-tone")).toBe("failed");
      expect(reachedBar?.getAttribute("data-empty")).toBe("");
    } finally {
      useLocaleStore.getState().setLanguage("en");
      vi.useRealTimers();
    }
  });

  it("distinguishes measured 0% from unmeasured limited, restricted, stale, and expired windows", () => {
    const now = new Date().toISOString();
    const resetsAt = new Date(Date.now() + 3_600_000).toISOString();
    const base: RateLimitWindow = {
      provider: "codex",
      windowId: "weekly",
      label: "Weekly",
      status: "ok",
      usedPercent: 100,
      usedPercentAt: now,
      resetsAt,
      observedAt: now,
      stale: false,
    };
    expect(remainingLimit(base)).toBe(0);
    expect(remainingLimit({ ...base, status: "limited", usedPercent: null })).toBeNull();
    expect(remainingLimit({ ...base, status: "restricted", usedPercent: null })).toBeNull();
    expect(remainingLimit({ ...base, status: "stale", usedPercent: 25 })).toBeNull();
    expect(remainingLimit({ ...base, status: "expired", usedPercent: 25 })).toBeNull();
    expect(remainingLimit({ ...base, status: "unknown", usedPercent: null })).toBeNull();
  });

  it("renders per-run and per-task token usage with unpriced null cost instead of $0.00", () => {
    expect(nullableCostText(null, 0, 0)).toMatch(/^(Unpriced|미집계)$/);
    expect(nullableCostText(null, 0.4, 0.4)).toMatch(
      /^(Unpriced \(≈ \$0\.40 known\)|미집계 \(확인된 비용 ≈ \$0\.40\))$/,
    );
    expect(nullableCostText(0.4, 0.4, 0.4)).toBe("≈ $0.40");

    const sample = mockBreakdown({ from: "2026-11-01", to: "2026-11-07", groupBy: "af_run" });
    const onGroupBy = vi.fn();
    const { rerender } = renderWithClient(
      <AfRunBreakdownCard breakdown={sample} groupBy="af_run" onGroupBy={onGroupBy} />,
    );
    expect(screen.getByTestId("tokens-per-completed-run").textContent).toBe("250k");
    expect(screen.getByTestId("tokens-per-completed-task").textContent).toBe("250k");
    expect(screen.getByTestId("af-run-total-cost").textContent).toMatch(/Unpriced|미집계/);
    expect(screen.getByTestId("af-run-total-cost").textContent).not.toContain("$0.00");
    expect(screen.getAllByTestId("af-run-usage-row")).toHaveLength(2);
    expect(screen.getByText("run-checkout-1")).toBeTruthy();
    expect(screen.getByText(/^(Unpriced|미집계)$/)).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "By task" }));
    expect(onGroupBy).toHaveBeenCalledWith("af_task");

    rerender(<AfRunBreakdownCard breakdown={sample} groupBy="af_task" onGroupBy={onGroupBy} />);
    expect(screen.getAllByTestId("af-task-usage-row")).toHaveLength(2);
    expect(screen.getByText("task-checkout-retry")).toBeTruthy();

    rerender(
      <AfRunBreakdownCard
        breakdown={{
          groupBy: "af_run",
          from: "2026-11-01",
          to: "2026-11-07",
          afRuns: [],
          afTasks: [],
          afRunSummary: {
            totalRuns: 0,
            completedRuns: 0,
            totalTasks: 0,
            completedTasks: 0,
            totalTokens: 0,
            unknownTokenTurns: 0,
            completedRunTokens: 0,
            completedTaskTokens: 0,
            tokensPerCompletedRun: null,
            tokensPerCompletedTask: null,
            costUsd: 0,
            knownCostUsd: 0,
            estimatedCostUsd: 0,
            unpricedTurns: 0,
            turns: 0,
            sessions: 0,
          },
        }}
        groupBy="af_run"
        onGroupBy={onGroupBy}
      />,
    );
    expect(screen.getByTestId("af-run-total-cost").textContent).toBe("—");
    expect(screen.getByText("No tracked turns")).toBeTruthy();

    rerender(
      <AfRunBreakdownCard
        breakdown={undefined}
        groupBy="af_run"
        onGroupBy={onGroupBy}
        isError
        errorMessage="HTTP 500"
      />,
    );
    expect(screen.getByTestId("af-run-breakdown-error").textContent).toContain("HTTP 500");
  });

  it("shows no token drop or zero cache write when every turn lacks token counts", () => {
    const report = mockReport({ from: "2026-12-01", to: "2026-12-07" });
    const totals = {
      ...report.totals,
      inputTokens: 0,
      outputTokens: 0,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      displayOutputTokens: 0,
      totalTokens: 0,
      cacheHitRate: null,
      unknownTokenTurns: report.totals.turns,
    };
    renderWithClient(
      <UsageTotals
        report={{ ...report, totals, previousTotals: { ...report.totals, costUsd: 0 } }}
      />,
    );
    expect(screen.queryByTitle(/Compared with the previous period/)).toBeNull();
    expect(screen.getAllByText("Token counts not reported")).toHaveLength(2);
    expect(screen.queryByText(/written to cache/)).toBeNull();
  });

  it("keeps snapshot refetchable after DailyChart hover when mounted alongside useSnapshot", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const getSnapshot = vi.fn().mockResolvedValue(baseSnapshot);
    client.getSnapshot = getSnapshot;
    const report = mockReport({ from: "2026-11-01", to: "2026-11-07" });

    const rendered = renderWithClient(
      <>
        <SnapshotStatusProbe />
        <DailyChart report={report} dimension="provider" metric="tokens" />
      </>,
      client,
    );

    await waitFor(() => {
      expect(screen.getByTestId("snapshot-status").textContent).toBe("success");
    });

    const segment = screen.getAllByTestId("chart-bar-segment")[0];
    if (!segment) throw new Error("Expected at least one chart bar segment");
    fireEvent.mouseEnter(segment);
    expect(screen.getByTestId("daily-chart-readout")).toBeTruthy();

    getSnapshot.mockClear();
    await rendered.queryClient.invalidateQueries({ queryKey: snapshotKey });
    await waitFor(() => {
      expect(getSnapshot).toHaveBeenCalledTimes(1);
    });
    expect(screen.getByTestId("snapshot-status").textContent).toBe("success");
  });
});
