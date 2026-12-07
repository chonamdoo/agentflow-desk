import { FactoryLimits, FactoryStatus, type Project } from "@codeden/contracts";
import { screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { StatsStrip } from "@/components/factory-view/stats-strip";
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
});
