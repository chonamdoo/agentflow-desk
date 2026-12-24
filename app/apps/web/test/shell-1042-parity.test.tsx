import type { EventEnvelope } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StartComposer } from "@/components/orchestration/role-chat";
import {
  AmbientStatusFooter,
  AmbientTopBar,
  formatTodayUsageCost,
  msUntilNextLocalMidnight,
} from "@/components/shell/ambient-bar";
import { resolveShellRoute } from "@/components/shell/shell-routes";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { localTzOffsetMinutes } from "@/components/usage/format";
import { mockUsageApi } from "@/components/usage/mock-data";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { SchedulesPage } from "@/routes/schedules";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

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
  it("resolves /schedules route and renders sidebar 일정 item + filter shortcut", async () => {
    expect(resolveShellRoute("/schedules")).toEqual({
      titleKey: "nav.schedules",
      customTitle: null,
      showMobileBottomNav: true,
      mobileTab: null,
    });
    useLocaleStore.getState().setLanguage("ko");
    renderWithClient(<Sidebar width={240} enableLiveBots={false} />, createMockClient(), {
      withRouter: true,
    });

    const schedulesIcon = await screen.findByTestId("sidebar-schedules");
    expect(schedulesIcon.closest("a")?.getAttribute("href")).toBe("/schedules");
    expect(screen.getByTestId("sidebar-tree-root").textContent).toContain("일정");
    expect(screen.getByTestId("sidebar-tree-root").textContent).toContain("운영 점검");
    expect(screen.getByTestId("sidebar-filter-input")).toBeTruthy();
  });

  it("renders SchedulesPage with real upcoming runs and project links", async () => {
    const client = createMockClient();
    const upcomingSpy = vi.spyOn(client.automations, "upcoming").mockResolvedValue([
      {
        automationId: "auto-1",
        name: "Daily check",
        projectId: "p-storefront",
        at: new Date(Date.now() + 3600_000).toISOString(),
        workKey: "task:daily-check",
        skipped: false,
      },
    ]);

    renderWithClient(<SchedulesPage />, client, { withRouter: true });
    expect(await screen.findByText("Daily check")).toBeTruthy();
    expect(upcomingSpy).toHaveBeenCalledWith(undefined, 20);
  });

  it("shows explicit alert + Retry on SchedulesPage query error instead of empty state", async () => {
    const client = createMockClient();
    const upcomingSpy = vi
      .spyOn(client.automations, "upcoming")
      .mockRejectedValueOnce(new Error("Scheduler offline"))
      .mockResolvedValueOnce([
        {
          automationId: "auto-recovered",
          name: "Recovered nightly audit",
          projectId: "p-storefront",
          at: new Date(Date.now() + 7200_000).toISOString(),
          workKey: "task:nightly-audit",
          skipped: false,
        },
      ]);

    renderWithClient(<SchedulesPage />, client, { withRouter: true });
    const alert = await screen.findByTestId("schedules-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("Scheduler offline");
    expect(screen.queryByText("No upcoming scheduled runs")).toBeNull();
    expect(screen.queryByText("0 upcoming runs")).toBeNull();

    fireEvent.click(screen.getByTestId("schedules-retry"));
    expect(await screen.findByText("Recovered nightly audit")).toBeTruthy();
    expect(screen.queryByTestId("schedules-error")).toBeNull();
    expect(upcomingSpy).toHaveBeenCalledTimes(2);
  });

  it("opens real AmbientTopBar connection popover with network and channel links", async () => {
    renderWithClient(<AmbientTopBar enableLiveEstopStatus={false} />, createMockClient(), {
      withRouter: true,
    });

    const trigger = await screen.findByTestId("ambient-connection-menu");
    fireEvent.click(trigger);

    const popover = await screen.findByTestId("ambient-connection-popover");
    const links = Array.from(popover.querySelectorAll("a")).map((a) => a.getAttribute("href"));
    expect(links).toContain("/settings/network");
    expect(links).toContain("/channels");
  });

  it("renders today usage and confirm count in AmbientStatusFooter while preserving idle state", async () => {
    const base = createMockClient();
    const idleClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          inbox: [],
          sessions: snap.sessions.map((s) => ({ ...s, status: "idle" as const })),
          af: snap.af ? { ...snap.af, runs: [], hold: null } : snap.af,
        };
      },
    };
    useConnectionStore.setState({ socket: "open" });
    renderWithClient(<AmbientStatusFooter enableLiveQuota={false} />, idleClient, {
      withRouter: true,
    });

    const footer = await screen.findByTestId("ambient-footer");
    expect(footer.getAttribute("data-idle")).toBe("true");
    expect(footer.hidden).toBe(true);
    expect(screen.queryByTestId("statusbar-connection")).toBeNull();
    const todayLink = screen.getByTestId("statusbar-today");
    expect(todayLink.getAttribute("href")).toBe("/reports");
    expect(todayLink.getAttribute("data-state")).toBe("idle");
    expect(todayLink.textContent).toContain("Today —");
    const confirmLink = screen.getByTestId("statusbar-needs-you");
    expect(confirmLink.getAttribute("href")).toBe("/inbox");
    expect(confirmLink.textContent).toContain("0");
  });

  it("refetches AmbientStatusFooter today usage on live turn completion and avoids false $0.00 on error", async () => {
    const baseLimits = await mockUsageApi.limits();
    const baseReport = await mockUsageApi.report({ from: "2026-12-14", to: "2026-12-14" });
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    const reportSpy = vi
      .spyOn(mockUsageApi, "report")
      .mockResolvedValueOnce({
        ...baseReport,
        totals: {
          ...baseReport.totals,
          turns: 1,
          costUsd: 0.25,
          resolvedCostUsd: 0.25,
          costStatus: "reported",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
      })
      .mockResolvedValueOnce({
        ...baseReport,
        totals: {
          ...baseReport.totals,
          turns: 2,
          costUsd: 0.75,
          resolvedCostUsd: 0.75,
          costStatus: "reported",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
      });

    useConnectionStore.setState({ socket: "open" });
    renderWithClient(<AmbientStatusFooter enableLiveQuota />, createMockClient(), {
      withRouter: true,
    });

    const todayLink = await screen.findByTestId("statusbar-today");
    await waitFor(() => {
      expect(todayLink.getAttribute("data-state")).toBe("ready");
      expect(todayLink.textContent).toContain("Today 1 · $0.25");
    });

    act(() => {
      const ev: EventEnvelope = {
        seq: 42,
        ts: "2026-12-14T00:00:00.000Z",
        sessionId: "sess-1",
        type: "agent.turn.completed",
        payload: {
          type: "turn.completed",
          threadId: "th-1",
          turnId: "turn-1",
        },
      };
      for (const listener of liveListeners) listener(ev);
    });

    await waitFor(() => {
      expect(reportSpy).toHaveBeenCalledTimes(2);
      expect(todayLink.textContent).toContain("Today 2 · $0.75");
    });

    cleanup();
    liveListeners.clear();
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    vi.spyOn(mockUsageApi, "report").mockRejectedValueOnce(new Error("Usage API unavailable"));

    renderWithClient(<AmbientStatusFooter enableLiveQuota />, createMockClient(), {
      withRouter: true,
    });

    const errorLink = await screen.findByTestId("statusbar-today");
    await waitFor(() => {
      expect(errorLink.getAttribute("data-state")).toBe("error");
    });
    expect(errorLink.textContent).toContain("Today —");
    expect(errorLink.textContent).not.toContain("$0.00");
  });

  it("rolls over today usage across continuous active midnight (23:59:55 + 125s), second midnight, focus return, DST helper, and cleans up timer on unmount", async () => {
    const baseLimits = await mockUsageApi.limits();
    const baseReport = await mockUsageApi.report({ from: "2026-12-14", to: "2026-12-14" });

    vi.useFakeTimers();
    const start = new Date(2026, 11, 14, 23, 59, 55, 0);
    vi.setSystemTime(start);

    expect(msUntilNextLocalMidnight(start)).toBe(5_050);
    const localNextDay = new Date(2026, 2, 9, 0, 0, 0, 0);
    const dstSample = new Date(2026, 2, 8, 0, 30, 0, 0);
    expect(msUntilNextLocalMidnight(dstSample)).toBe(
      Math.max(50, localNextDay.getTime() - dstSample.getTime() + 50),
    );

    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    const queriedDates: Array<{ from?: string; to?: string; tzOffsetMinutes?: number }> = [];
    const expectedTz = localTzOffsetMinutes(start);
    vi.spyOn(mockUsageApi, "report").mockImplementation(async (params) => {
      queriedDates.push({
        from: params?.from,
        to: params?.to,
        tzOffsetMinutes: params?.tzOffsetMinutes,
      });
      const dayNum = Number(params?.from?.slice(-2) ?? "14");
      return {
        ...baseReport,
        totals: {
          ...baseReport.totals,
          turns: dayNum,
          costUsd: dayNum / 10,
          resolvedCostUsd: dayNum / 10,
          costStatus: "reported",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
      };
    });

    useConnectionStore.setState({ socket: "open" });
    const { unmount } = renderWithClient(
      <AmbientStatusFooter enableLiveQuota />,
      createMockClient(),
      { withRouter: true },
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(queriedDates.at(-1)).toEqual({
      from: "2026-12-14",
      to: "2026-12-14",
      tzOffsetMinutes: expectedTz,
    });
    expect(screen.getByTestId("statusbar-today").textContent).toContain("Today 14 · $1.40");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(125_000);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(queriedDates.at(-1)).toEqual({
      from: "2026-12-15",
      to: "2026-12-15",
      tzOffsetMinutes: expectedTz,
    });
    expect(screen.getByTestId("statusbar-today").textContent).toContain("Today 15 · $1.50");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000 + 5_000);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(queriedDates.at(-1)).toEqual({
      from: "2026-12-16",
      to: "2026-12-16",
      tzOffsetMinutes: expectedTz,
    });
    expect(screen.getByTestId("statusbar-today").textContent).toContain("Today 16 · $1.60");

    vi.setSystemTime(new Date(2026, 11, 17, 23, 59, 50, 0));
    await act(async () => {
      fireEvent.focus(window);
      await vi.advanceTimersByTimeAsync(10);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(queriedDates.at(-1)).toEqual({
      from: "2026-12-17",
      to: "2026-12-17",
      tzOffsetMinutes: expectedTz,
    });
    expect(screen.getByTestId("statusbar-today").textContent).toContain("Today 17 · $1.70");

    const countBeforeUnmount = queriedDates.length;
    unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(20_000);
    });
    expect(queriedDates.length).toBe(countBeforeUnmount);
  });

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

  it("distinguishes no_data, unknown, partial, estimated, reported, and true $0.00 in today footer", async () => {
    const baseLimits = await mockUsageApi.limits();
    const baseReport = await mockUsageApi.report({ from: "2026-12-15", to: "2026-12-15" });
    const tEn = (
      key: "ambient.todayNoData" | "ambient.todayCostUnknown" | "ambient.todayCostPartial",
      vars?: Record<string, string | number>,
    ) => {
      if (key === "ambient.todayNoData") return "—";
      if (key === "ambient.todayCostUnknown") return "Unpriced";
      return `Partial ${vars?.cost ?? ""}`;
    };

    const baseTotals = {
      ...baseReport.totals,
      inputTokens: 100,
      outputTokens: 50,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      sessions: 1,
      cacheHitRate: null,
    };

    expect(
      formatTodayUsageCost(
        {
          ...baseTotals,
          turns: 0,
          costUsd: 0,
          resolvedCostUsd: null,
          costStatus: "no_data",
          usageStatus: "no_data",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
        tEn,
      ),
    ).toEqual({ costText: "—", costStatus: "no_data" });

    expect(
      formatTodayUsageCost(
        {
          ...baseTotals,
          turns: 2,
          costUsd: 0,
          resolvedCostUsd: null,
          costStatus: "unknown",
          usageStatus: "observed",
          estimatedCostUsd: 0,
          unpricedTurns: 2,
        },
        tEn,
      ),
    ).toEqual({ costText: "Unpriced", costStatus: "unknown" });

    expect(
      formatTodayUsageCost(
        {
          ...baseTotals,
          turns: 3,
          costUsd: 1.2,
          resolvedCostUsd: 1.2,
          costStatus: "partial",
          usageStatus: "observed",
          estimatedCostUsd: 0,
          unpricedTurns: 1,
        },
        tEn,
      ),
    ).toEqual({ costText: "Partial $1.20", costStatus: "partial" });

    expect(
      formatTodayUsageCost(
        {
          ...baseTotals,
          turns: 2,
          costUsd: 0.85,
          resolvedCostUsd: 0.85,
          costStatus: "estimated",
          usageStatus: "observed",
          estimatedCostUsd: 0.85,
          unpricedTurns: 0,
        },
        tEn,
      ),
    ).toEqual({ costText: "≈ $0.85", costStatus: "estimated" });

    expect(
      formatTodayUsageCost(
        {
          ...baseTotals,
          turns: 2,
          costUsd: 1.4,
          resolvedCostUsd: 1.4,
          costStatus: "reported",
          usageStatus: "observed",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
        tEn,
      ),
    ).toEqual({ costText: "$1.40", costStatus: "reported" });

    expect(
      formatTodayUsageCost(
        {
          ...baseTotals,
          turns: 1,
          costUsd: 0,
          resolvedCostUsd: 0,
          costStatus: "reported",
          usageStatus: "observed",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
        tEn,
      ),
    ).toEqual({ costText: "$0.00", costStatus: "reported" });

    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    vi.spyOn(mockUsageApi, "report").mockResolvedValueOnce({
      ...baseReport,
      totals: {
        ...baseTotals,
        turns: 2,
        costUsd: 0,
        resolvedCostUsd: null,
        costStatus: "unknown",
        usageStatus: "observed",
        estimatedCostUsd: 0,
        unpricedTurns: 2,
      },
    });
    renderWithClient(<AmbientStatusFooter enableLiveQuota />, createMockClient(), {
      withRouter: true,
    });
    const link = await screen.findByTestId("statusbar-today");
    await waitFor(() => {
      expect(link.getAttribute("data-cost-status")).toBe("unknown");
    });
    expect(link.textContent).toContain("Today 2 · Unpriced");
    expect(link.textContent).not.toContain("$0.00");
  });

  it.each(["orchestrator", "pm"] as const)(
    "auto-focuses %s StartComposer on desktop initial mount even after checkingDrafts unlocks",
    async (kind) => {
      useConnectionStore.setState({ auth: "ok", checkingDrafts: true });
      renderWithClient(
        <StartComposer
          kind={kind}
          focusedStart={kind === "pm"}
          projectId={kind === "pm" ? "p-storefront" : null}
        />,
        createMockClient(),
        {
          withRouter: true,
        },
      );
      const ta = await screen.findByRole("textbox");
      expect(document.activeElement).not.toBe(ta);
      act(() => {
        useConnectionStore.setState({ checkingDrafts: false });
      });
      await waitFor(() => expect(document.activeElement).toBe(ta));
    },
  );

  it.each(["orchestrator", "pm"] as const)(
    "never steals user focus or modal focus when %s StartComposer unlocks after checkingDrafts",
    async (kind) => {
      useConnectionStore.setState({ auth: "ok", checkingDrafts: true });
      const first = renderWithClient(
        <>
          <button type="button" data-testid="other-focusable">
            Other
          </button>
          <StartComposer
            kind={kind}
            focusedStart={kind === "pm"}
            projectId={kind === "pm" ? "p-storefront" : null}
          />
        </>,
        createMockClient(),
        { withRouter: true },
      );
      const otherBtn = await screen.findByTestId("other-focusable");
      otherBtn.focus();
      expect(document.activeElement).toBe(otherBtn);
      act(() => {
        useConnectionStore.setState({ checkingDrafts: false });
      });
      expect(document.activeElement).toBe(otherBtn);
      first.unmount();

      useConnectionStore.setState({ auth: "ok", checkingDrafts: true });
      renderWithClient(
        <>
          <div role="dialog" aria-modal="true" data-testid="open-modal">
            Modal
          </div>
          <StartComposer
            kind={kind}
            focusedStart={kind === "pm"}
            projectId={kind === "pm" ? "p-storefront" : null}
          />
        </>,
        createMockClient(),
        { withRouter: true },
      );
      const ta = await screen.findByRole("textbox");
      act(() => {
        useConnectionStore.setState({ checkingDrafts: false });
      });
      expect(document.activeElement).not.toBe(ta);
    },
  );

  it("switches projects from the AmbientTopBar title, and the current one opens its project page", async () => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const project = snapshot.projects[0];
    if (!project) throw new Error("expected mock project");

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const rootRoute = createRootRoute();
    const projectNewRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/projects/$projectId/new",
      component: () => <AmbientTopBar enableLiveEstopStatus={false} />,
    });
    const projectHomeRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/projects/$projectId",
      component: () => <AmbientTopBar enableLiveEstopStatus={false} />,
    });
    const router = createRouter({
      routeTree: rootRoute.addChildren([projectNewRoute, projectHomeRoute]),
      history: createMemoryHistory({ initialEntries: [`/projects/${project.id}/new`] }),
    });

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const menu = await screen.findByTestId("project-title-menu");
    expect(menu.textContent).toBe(project.name);
    expect(screen.getByRole("button", { name: project.name })).toBe(menu);
    expect(menu.getAttribute("title")).toContain(project.name);
    expect(screen.queryByTestId("ambient-route-title")).toBeNull();
    fireEvent.pointerDown(menu, { button: 0, pointerType: "mouse" });
    const list = await screen.findByTestId("project-title-menu-list");
    const current = list.querySelector('[data-current="true"]');
    expect(current?.getAttribute("href")).toBe(`/projects/${project.id}`);
    const other = snapshot.projects.find((p) => p.id !== project.id && !p.archivedAt);
    expect(list.querySelector(`a[href="/projects/${other?.id}/new"]`)).toBeTruthy();
  });
});
