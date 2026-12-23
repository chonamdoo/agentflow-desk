import { FactoryLimits, FactoryStatus, Project } from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { StatsStrip } from "@/components/factory-view/stats-strip";
import { FactoryNotConnectedError, httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { renderWithClient } from "./utils";

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

function makeStatus(patch: Partial<FactoryStatus> = {}): FactoryStatus {
  return FactoryStatus.parse({
    projectId: storefront.id,
    mode: "software_factory",
    experimental: true,
    loopState: "idle",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 25 } }),
    tuning: {},
    spendToday: 0,
    mergesToday: 0,
    consecutiveFailures: 0,
    activeSessions: 0,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
    ...patch,
  });
}

describe("Factory spendToday scalar alignment (G-23)", () => {
  it("renders scalar spendToday in FactoryPanel from mock fixtures and live-shaped responses", async () => {
    const client = createMockClient();
    const { unmount } = renderWithClient(<FactoryPanel project={storefront} />, client, {
      withRouter: true,
    });
    const panel = await screen.findByTestId("factory-panel");
    expect(panel.textContent).toContain("$15 / $25");
    expect(panel.textContent).toContain("$15 spent today");
    unmount();

    const scalarClient = createMockClient();
    vi.spyOn(scalarClient.factory, "status").mockResolvedValue(
      makeStatus({ spendToday: 4.5, limits: FactoryLimits.parse({ dailyBudget: { usd: 20 } }) }),
    );
    const second = renderWithClient(<FactoryPanel project={storefront} />, scalarClient, {
      withRouter: true,
    });
    const scalarPanel = await screen.findByTestId("factory-panel");
    expect(scalarPanel.textContent).toContain("$4.50 / $20");
    expect(scalarPanel.textContent).toContain("$4.50 spent today");
    second.unmount();

    const nullClient = createMockClient();
    vi.spyOn(nullClient.factory, "status").mockResolvedValue(
      makeStatus({ spendToday: null as unknown as FactoryStatus["spendToday"] }),
    );
    renderWithClient(<FactoryPanel project={storefront} />, nullClient, {
      withRouter: true,
    });
    const nullPanel = await screen.findByTestId("factory-panel");
    expect(nullPanel.textContent).toContain("$0.00 / $25");
    expect(nullPanel.textContent).toContain("$0.00 spent today");
  });

  it("renders scalar and token-only spendToday safely in StatsStrip", () => {
    const { container, rerender } = renderWithClient(
      <StatsStrip f={makeStatus({ spendToday: 12.5 })} />,
    );
    const spendTile = container.querySelector('[data-stat="spend"]');
    expect(spendTile?.textContent).toContain("$13");
    expect(spendTile?.textContent).toContain("of $25");

    rerender(
      <StatsStrip
        f={makeStatus({
          spendToday: { usd: 0, tokens: 50_000 },
          limits: FactoryLimits.parse({ dailyBudget: { tokens: 100_000 } }),
        })}
      />,
    );
    expect(container.querySelector('[data-stat="spend"]')?.textContent).toContain("50K");
    expect(container.querySelector('[data-stat="spend"]')?.textContent).toContain("of 100K tokens");
  });

  it("adapts attached real-server FactoryProjectState responses into FactoryStatus without losing detached-worker errors", async () => {
    const attachedWithoutInlineLimits = {
      projectId: storefront.id,
      loop: {
        projectId: storefront.id,
        state: "idle",
        loop: {
          mode: "software_factory",
          worker: { attached: true, reason: "" },
          pausedReason: null,
          spendToday: 12.5,
          consecutiveFailures: 0,
          currentDay: "2026-12-07",
          lastPassAt: "2026-12-07T09:00:00Z",
        },
        updatedAt: "2026-12-07T09:00:00Z",
      },
      items: [],
      held: [],
      digests: [
        {
          id: "digest-1",
          day: "2026-12-07",
          digest: {
            id: "digest-1",
            projectId: storefront.id,
            day: "2026-12-07",
            shipped: [{ itemId: "item-1", title: "Search" }],
            rejected: [],
            waiting: [{ itemId: "item-2", title: "Filters", stage: "building" }],
            totalItems: 2,
            text: "Factory digest (2026-12-07): 1 shipped, 0 rejected, 1 waiting",
            createdAt: "2026-12-07T09:00:00Z",
          },
          createdAt: "2026-12-07T09:00:00Z",
        },
      ],
      lessons: [],
      worker: { attached: true, reason: "" },
    };
    const fetcher: Fetcher = {
      get: async <T,>(path: string, parse?: (v: unknown) => T) => {
        const body =
          path === "/snapshot"
            ? {
                projects: [
                  {
                    id: storefront.id,
                    autonomyMode: "software_factory",
                    killSwitch: false,
                    factoryLimits: { dailyBudgetUsd: 25 },
                  },
                ],
                settings: { factory: { killSwitch: false } },
              }
            : attachedWithoutInlineLimits;
        return (parse ? parse(body) : body) as T;
      },
      call: async <T,>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse(attachedWithoutInlineLimits) : attachedWithoutInlineLimits) as T,
      post: async <T,>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse(attachedWithoutInlineLimits) : attachedWithoutInlineLimits) as T,
      raw: async () => new Response(null),
    };

    const status = await httpFactoryApi(fetcher).status(storefront.id);
    expect(status.spendToday).toBe(12.5);
    expect(status.limits.dailyBudget.usd).toBe(25);
    expect(status.loopState).toBe("idle");
    expect(status.lastDigest).toMatchObject({
      day: "2026-12-07",
      shipped: [{ itemId: "item-1", title: "Search" }],
      waiting: [{ itemId: "item-2", title: "Filters" }],
    });

    const nullSpend = {
      ...attachedWithoutInlineLimits,
      loop: {
        ...attachedWithoutInlineLimits.loop,
        loop: { ...attachedWithoutInlineLimits.loop.loop, spendToday: null },
      },
    };
    const nullStatus = await httpFactoryApi({
      ...fetcher,
      get: async <T,>(path: string, parse?: (v: unknown) => T) =>
        (parse ? parse(path === "/snapshot" ? { projects: [] } : nullSpend) : nullSpend) as T,
    }).status(storefront.id);
    expect(nullStatus.spendToday).toBe(0);

    const detached = {
      ...attachedWithoutInlineLimits,
      worker: { attached: false, reason: "no_autonomous_worker_attached" },
    };
    await expect(
      httpFactoryApi({
        ...fetcher,
        get: async <T,>(_path: string, parse?: (v: unknown) => T) =>
          (parse ? parse(detached) : detached) as T,
      }).status(storefront.id),
    ).rejects.toBeInstanceOf(FactoryNotConnectedError);

    const attachedWithInlineLimitsGlobalStop = {
      ...attachedWithoutInlineLimits,
      loop: {
        ...attachedWithoutInlineLimits.loop,
        state: "stopped",
        loop: {
          ...attachedWithoutInlineLimits.loop.loop,
          limits: { dailyBudgetUsd: 25 },
          reason: "global_kill_switch",
        },
      },
    };
    const globalStopStatus = await httpFactoryApi({
      ...fetcher,
      get: async <T,>(path: string, parse?: (v: unknown) => T) => {
        const body =
          path === "/snapshot"
            ? {
                projects: [
                  {
                    id: storefront.id,
                    autonomyMode: "software_factory",
                    killSwitch: false,
                    factoryLimits: { dailyBudgetUsd: 25 },
                  },
                ],
                settings: { factory: { killSwitch: true } },
              }
            : attachedWithInlineLimitsGlobalStop;
        return (parse ? parse(body) : body) as T;
      },
    }).status(storefront.id);
    expect(globalStopStatus.killSwitch).toBe(false);
    expect(globalStopStatus.globalKillSwitch).toBe(true);
    expect(globalStopStatus.loopState).toBe("stopped");
    expect(globalStopStatus.limits.dailyBudget.usd).toBe(25);

    const directStatusPayload = {
      ...makeStatus({
        spendToday: 12.5,
        limits: FactoryLimits.parse({ dailyBudget: { usd: 50 } }),
      }),
      worker: { attached: true, reason: "" },
    };
    const snapshotSpy = vi.fn(async () => ({
      projects: [
        {
          id: storefront.id,
          autonomyMode: "software_factory",
          killSwitch: true,
          factoryLimits: { dailyBudgetUsd: 25 },
        },
      ],
      settings: { factory: { killSwitch: true } },
    }));
    const directStatus = await httpFactoryApi({
      ...fetcher,
      get: async <T,>(path: string, parse?: (v: unknown) => T) => {
        const body = path === "/snapshot" ? await snapshotSpy() : directStatusPayload;
        return (parse ? parse(body) : body) as T;
      },
    }).status(storefront.id);
    expect(snapshotSpy).not.toHaveBeenCalled();
    expect(directStatus.limits.dailyBudget.usd).toBe(50);
    expect(directStatus.loopState).toBe("idle");
    expect(directStatus.killSwitch).toBe(false);
    expect(directStatus.globalKillSwitch).toBe(false);

    const invalidSpend = {
      ...attachedWithoutInlineLimits,
      loop: {
        ...attachedWithoutInlineLimits.loop,
        loop: { ...attachedWithoutInlineLimits.loop.loop, spendToday: -99 },
      },
    };
    await expect(
      httpFactoryApi({
        ...fetcher,
        get: async <T,>(_path: string, parse?: (v: unknown) => T) =>
          (parse ? parse(invalidSpend) : invalidSpend) as T,
      }).status(storefront.id),
    ).rejects.toThrow();
  });

  it("reads the limits the server enforces, whichever client saved them", async () => {
    const limits = {
      dailyBudget: { usd: 5 },
      dailyBudgetUsd: 25,
      itemBudgetUsd: 4,
      maxConcurrentSessions: 1,
      maxConcurrentBuilds: 3,
      consecutiveFailureLimit: 6,
      maxOpenPrs: 1,
      maxReviewableLines: 300,
      maxReviewableFiles: 12,
    };
    const item = (id: string, stage: string) => ({ id, workKey: `issue:${id}`, stage, item: {} });
    const body = {
      projectId: storefront.id,
      loop: {
        state: "idle",
        loop: { mode: "software_factory", worker: { attached: true }, spendToday: 0, limits },
        updatedAt: "2026-12-07T09:00:00Z",
      },
      items: [item("1", "verifying"), item("2", "building"), item("3", "queued")],
      worker: { attached: true, reason: "" },
    };
    let saved: object = limits;
    const get = async <T,>(path: string, parse?: (v: unknown) => T) => {
      const raw = path.endsWith("/factory")
        ? body
        : { projects: [{ id: storefront.id, factoryLimits: saved }] };
      return parse ? parse(raw) : (raw as T);
    };
    const expected = {
      dailyBudget: { usd: 25 },
      itemBudget: { usd: 4 },
      maxConcurrentSessions: 3,
      pauseAfterConsecutiveFailures: 6,
      maxOpenPrs: 1,
      maxReviewableLines: 300,
      maxReviewableFiles: 12,
    };
    const status = await httpFactoryApi({ get } as unknown as Fetcher).status(storefront.id);
    expect(status.limits).toMatchObject(expected);
    expect(status.wip).toMatchObject({ openPrs: 1, limit: 1, holding: true });
    saved = { ...limits, maxOpenPrs: 5 };
    const raised = await httpFactoryApi({ get } as unknown as Fetcher).status(storefront.id);
    expect(raised.limits.maxOpenPrs).toBe(5);
    expect(raised.wip).toMatchObject({ openPrs: 1, limit: 5, holding: false });
    expect(Project.parse({ ...storefront, factoryLimits: limits }).factoryLimits).toMatchObject(
      expected,
    );
  });
});
