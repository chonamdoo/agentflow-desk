import { FactoryLimits, FactoryStatus, type Project } from "@codeden/contracts";
import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { budgetGauge } from "@/components/factory-view/scene/scene-model";
import { httpFactoryApi } from "@/lib/api/factory-api";
import type { Fetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { FactoryViewPage } from "@/routes/factory-view";
import { renderWithClient } from "./utils";

vi.mock("@/components/factory-view/floor/floor-scene", () => ({
  FloorScene: () => <div data-testid="floor-scene" />,
}));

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
    spendToday: 12.5,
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

function attachedState(startThrottle: unknown) {
  return {
    projectId: storefront.id,
    loop: {
      projectId: storefront.id,
      state: "idle",
      loop: {
        mode: "software_factory",
        worker: { attached: true, reason: "" },
        pausedReason: null,
        spendToday: 0,
        consecutiveFailures: 0,
        lastPassAt: "2026-12-11T09:00:00Z",
        startThrottle,
      },
      updatedAt: "2026-12-11T09:00:00Z",
    },
    items: [],
    worker: { attached: true, reason: "" },
    startThrottle,
  };
}

function fetcherFor(body: unknown): Fetcher {
  return {
    get: async <T,>(path: string, parse?: (v: unknown) => T) => {
      const payload = path === "/snapshot" ? { projects: [] } : body;
      return (parse ? parse(payload) : payload) as T;
    },
    call: async <T,>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    post: async <T,>(_p: string, _b?: unknown, parse?: (v: unknown) => T) =>
      (parse ? parse(body) : body) as T,
    raw: async () => new Response(null),
  };
}

describe("factory startThrottle (CONTRACTS §7.7)", () => {
  it("reads startThrottle from the real-server factory response and rejects malformed values", async () => {
    const throttle = { reason: "cost_unknown", detail: "usd_missing" };
    const status = await httpFactoryApi(fetcherFor(attachedState(throttle))).status(storefront.id);
    expect(status.startThrottle).toEqual(throttle);

    const cleared = await httpFactoryApi(fetcherFor(attachedState(null))).status(storefront.id);
    expect(cleared.startThrottle).toBeNull();

    await expect(
      httpFactoryApi(fetcherFor(attachedState({ reason: "gh_unavailable", detail: null }))).status(
        storefront.id,
      ),
    ).rejects.toThrow();

    const detached = {
      ...attachedState(throttle),
      worker: { attached: false, reason: "detached" },
    };
    await expect(httpFactoryApi(fetcherFor(detached)).status(storefront.id)).rejects.toMatchObject({
      startThrottle: throttle,
      reason: "detached",
    });
  });

  it("shows the throttle reason and detail in FactoryPanel and does not present spendToday as verified", async () => {
    const client = createMockClient();
    vi.spyOn(client.factory, "status").mockResolvedValue(
      makeStatus({ startThrottle: { reason: "cost_unknown", detail: "usd_missing" } }),
    );
    renderWithClient(<FactoryPanel project={storefront} />, client, { withRouter: true });
    const notice = await screen.findByTestId("factory-start-throttle");
    expect(notice.textContent).toContain("비용을 확인하지 못해 새 실행 시작을 멈춤");
    expect(notice.textContent).toContain("cost_unknown");
    expect(screen.getByTestId("factory-start-throttle-detail").textContent).toBe("usd_missing");
    const panel = screen.getByTestId("factory-panel");
    expect(panel.textContent).toContain("비용 미확인 / $25");
    expect(panel.textContent).not.toContain("$13");
  });

  it("shows the throttle on the Board and Floor without a verified spend value or gauge", async () => {
    const throttled = makeStatus({
      startThrottle: { reason: "cost_read_failed", detail: "af cost exited with code 1" },
    });
    const client = createMockClient();
    vi.spyOn(client.factory, "status").mockResolvedValue(throttled);
    const { container } = renderWithClient(<FactoryViewPage projectId={storefront.id} />, client, {
      withRouter: true,
    });
    const notice = await screen.findByTestId("factory-view-start-throttle");
    expect(notice.getAttribute("data-reason")).toBe("cost_read_failed");
    expect(notice.textContent).toContain("비용을 확인하지 못해 새 실행 시작을 멈춤");
    expect(screen.getByTestId("factory-view-start-throttle-detail").textContent).toBe(
      "af cost exited with code 1",
    );
    const spendTile = container.querySelector('[data-stat="spend"]');
    expect(spendTile?.textContent).toContain("비용 미확인");
    expect(spendTile?.textContent).not.toContain("$13");
    fireEvent.click(screen.getByTestId("factory-view-mode-floor"));
    await screen.findByTestId("floor-scene");
    expect(screen.queryByTestId("factory-view-stats")).toBeNull();
    expect(screen.getByTestId("factory-view-start-throttle").textContent).toContain(
      "cost_read_failed",
    );
    expect(screen.getByTestId("factory-view-start-throttle-detail").textContent).toBe(
      "af cost exited with code 1",
    );
    expect(budgetGauge(throttled)).toBeNull();

    const verified = makeStatus({ startThrottle: null });
    expect(budgetGauge(verified)).toBe(0.5);
  });
});
