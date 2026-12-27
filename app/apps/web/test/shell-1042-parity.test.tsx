import type { EventEnvelope } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { usageKeys, useUsageReport } from "@/components/usage/api";
import { localToday, localTzOffsetMinutes, shiftDay } from "@/components/usage/format";
import { mockUsageApi } from "@/components/usage/mock-data";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function RangeProbe({ range }: { range: { from: string; to: string } }) {
  useUsageReport(range);
  return null;
}

const liveListeners = vi.hoisted(() => new Set<(env: EventEnvelope) => void>());

vi.mock("@/lib/realtime", async () => {
  const actual = await vi.importActual<typeof import("@/lib/realtime")>("@/lib/realtime");
  return {
    ...actual,
    onLiveEvent: (listener: (env: EventEnvelope) => void) => {
      liveListeners.add(listener);
      return () => {
        liveListeners.delete(listener);
      };
    },
  };
});

afterEach(() => {
  cleanup();
  liveListeners.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("#1042 shared web shell parity (real routes and controls)", () => {
  it("sends non-UTC tzOffsetMinutes (+540 KST) and recomputes offset on focus/visibility return", async () => {
    const baseLimits = await mockUsageApi.limits();
    const baseReport = await mockUsageApi.report({ from: "2026-12-15", to: "2026-12-15" });
    let fakeGetTzOffset = -540;
    const tzSpy = vi
      .spyOn(Date.prototype, "getTimezoneOffset")
      .mockImplementation(() => fakeGetTzOffset);
    const seenQueries: Array<{ from?: string; to?: string; tzOffsetMinutes?: number }> = [];
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    vi.spyOn(mockUsageApi, "report").mockImplementation(async (params) => {
      seenQueries.push({
        from: params?.from,
        to: params?.to,
        tzOffsetMinutes: params?.tzOffsetMinutes,
      });
      return {
        ...baseReport,
        totals: {
          ...baseReport.totals,
          turns: 2,
          costUsd: 0.42,
          resolvedCostUsd: 0.42,
          costStatus: "reported",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
      };
    });

    try {
      expect(localTzOffsetMinutes(new Date())).toBe(540);
      renderWithClient(<AmbientStatusFooter enableLiveQuota />, createMockClient(), {
        withRouter: true,
      });
      await waitFor(() => {
        expect(seenQueries.some((q) => q.tzOffsetMinutes === 540)).toBe(true);
      });

      fakeGetTzOffset = 300;
      await act(async () => {
        fireEvent.focus(window);
      });
      await waitFor(() => {
        expect(seenQueries.some((q) => q.tzOffsetMinutes === -300)).toBe(true);
      });
    } finally {
      tzSpy.mockRestore();
    }
  });

  it("refreshes today on turn.failed without extra invalidations off /reports, and refreshes the active /reports range once per burst", async () => {
    const today = localToday();
    const range30d = { from: shiftDay(today, -29), to: today };
    const baseLimits = await mockUsageApi.limits();
    const baseReport = await mockUsageApi.report(range30d);
    const seenQueries: Array<{ from: string; to: string; tzOffsetMinutes?: number }> = [];
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    vi.spyOn(mockUsageApi, "report").mockImplementation(async (params) => {
      seenQueries.push({
        from: params.from,
        to: params.to,
        tzOffsetMinutes: params.tzOffsetMinutes,
      });
      return baseReport;
    });

    const mountAt = (path: string, withActiveRange: boolean) => {
      const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      const client = createMockClient();
      const router = createRouter({
        routeTree: createRootRoute({
          component: () => (
            <>
              <AmbientStatusFooter enableLiveQuota />
              {withActiveRange ? <RangeProbe range={range30d} /> : null}
            </>
          ),
        }),
        history: createMemoryHistory({ initialEntries: [path] }),
      });
      const view = render(
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>
            <TooltipProvider>
              <RouterProvider router={router} />
            </TooltipProvider>
          </QueryClientProvider>
        </ClientProvider>,
      );
      return { view, queryClient };
    };

    const emit = (env: EventEnvelope) => {
      for (const listener of liveListeners) listener(env);
    };
    const failedEvent = (seq: number): EventEnvelope => ({
      seq,
      ts: new Date().toISOString(),
      sessionId: "s-1",
      type: "agent.turn.failed",
      payload: {
        type: "turn.failed",
        threadId: "th-1",
        turnId: `t-${seq}`,
        error: { message: "boom" },
      },
    });
    const completedEvent = (seq: number): EventEnvelope => ({
      seq,
      ts: new Date().toISOString(),
      sessionId: "s-1",
      type: "agent.turn.completed",
      payload: {
        type: "turn.completed",
        threadId: "th-1",
        turnId: `t-${seq}`,
      },
    });

    const offReports = mountAt("/sessions/s-1", false);
    offReports.queryClient.setQueryData(usageKeys.report(range30d), baseReport);
    await waitFor(() => expect(seenQueries).toHaveLength(1));
    await act(async () => {
      emit(failedEvent(1));
    });
    await waitFor(() => expect(seenQueries).toHaveLength(2));
    expect(seenQueries[1]?.tzOffsetMinutes).toBeDefined();
    expect(offReports.queryClient.getQueryState(usageKeys.report(range30d))?.isInvalidated).toBe(
      false,
    );
    offReports.view.unmount();

    seenQueries.length = 0;
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const onReports = mountAt("/reports", true);
    await waitFor(() => expect(seenQueries).toHaveLength(2));
    await act(async () => {
      emit(completedEvent(2));
      emit(failedEvent(3));
    });
    await waitFor(() => expect(seenQueries).toHaveLength(4));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(350);
    });
    expect(seenQueries).toHaveLength(4);
    expect(seenQueries.slice(2).filter((q) => q.from === range30d.from)).toHaveLength(1);
    expect(seenQueries.slice(2).filter((q) => q.tzOffsetMinutes !== undefined)).toHaveLength(1);
    onReports.view.unmount();
  });
});
