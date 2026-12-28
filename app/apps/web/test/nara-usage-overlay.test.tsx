import type { RateLimitsResponse, RateLimitWindow, UsageReport } from "@codeden/contracts";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  collectStaleUsageTargets,
  computePaceKind,
  computeRemainingTimePercent,
  groupUsageLimitProviders,
  isLowRemaining,
  type MultiHostLimitsInput,
  NaraUsageOverlay,
  paceLabelText,
} from "@/components/nara";
import { BrandLogo } from "@/components/ui/brand-logo";

const BASE_NOW = Date.parse("2026-12-28T12:00:00.000Z");

function makeWindow(overrides: Partial<RateLimitWindow> = {}): RateLimitWindow {
  return {
    provider: "claude",
    accountId: "acct-1",
    accountLabel: "내 계정",
    windowId: "5h",
    label: "5시간 세션",
    status: "ok",
    usedPercent: 30,
    usedPercentAt: "2026-12-28T11:55:00.000Z",
    resetsAt: "2026-12-28T14:30:00.000Z",
    windowMinutes: 300,
    observedAt: "2026-12-28T11:55:00.000Z",
    stale: false,
    ...overrides,
  };
}

function makeReport(overrides: Partial<UsageReport> = {}): UsageReport {
  return {
    query: { from: "2026-12-22", to: "2026-12-28" },
    timezone: "Asia/Seoul",
    days: ["2026-12-27", "2026-12-28"],
    totals: {
      inputTokens: 12_000,
      outputTokens: 3_000,
      cacheReadTokens: 25_000,
      cacheWriteTokens: 5_000,
      reasoningTokens: 0,
      totalTokens: 45_000,
      costUsd: 2.5,
      resolvedCostUsd: 2.5,
      costStatus: "reported",
      usageStatus: "observed",
      estimatedCostUsd: 0,
      unpricedTurns: 0,
      turns: 4,
      sessions: 2,
      cacheHitRate: 0.7,
    },
    previousTotals: {
      inputTokens: 10_000,
      outputTokens: 2_000,
      cacheReadTokens: 20_000,
      cacheWriteTokens: 4_000,
      reasoningTokens: 0,
      totalTokens: 36_000,
      costUsd: 2.0,
      resolvedCostUsd: 2.0,
      costStatus: "reported",
      usageStatus: "observed",
      estimatedCostUsd: 0,
      unpricedTurns: 0,
      turns: 3,
      sessions: 1,
      cacheHitRate: 0.65,
    },
    series: {
      provider: [
        {
          key: "claude",
          label: "Claude",
          costUsd: 2.5,
          estimatedCostUsd: 0,
          tokens: 45_000,
          turns: 4,
          sessions: 2,
          dailyCostUsd: [1.0, 1.5],
          dailyTokens: [18_000, 27_000],
        },
      ],
      model: [
        {
          key: "claude-sonnet",
          label: "Sonnet",
          costUsd: 2.5,
          estimatedCostUsd: 0,
          tokens: 45_000,
          turns: 4,
          sessions: 2,
          dailyCostUsd: [1.0, 1.5],
          dailyTokens: [18_000, 27_000],
        },
      ],
      project: [],
      role: [],
      source: [],
    },
    topSessions: [],
    automations: {
      manualCostUsd: 2.5,
      automationCostUsd: 0,
      factoryCostUsd: 0,
      byAutomation: [],
    },
    averages: {
      perSessionUsd: 1.25,
      perMergedPrUsd: null,
      mergedPrs: 0,
    },
    billing: { claude: "subscription" },
    byInitiatorKind: [],
    ...overrides,
  };
}

describe("usage overlay pace model", () => {
  it("computes remaining time percent strictly from resetsAt and windowMinutes", () => {
    expect(computeRemainingTimePercent("2026-12-28T14:30:00.000Z", 300, BASE_NOW)).toBe(50);
    expect(computeRemainingTimePercent(null, 300, BASE_NOW)).toBeNull();
    expect(computeRemainingTimePercent("2026-12-28T14:30:00.000Z", null, BASE_NOW)).toBeNull();
    expect(computeRemainingTimePercent("2026-12-28T14:30:00.000Z", 0, BASE_NOW)).toBeNull();
    expect(computeRemainingTimePercent("2026-12-28T14:30:00.000Z", -10, BASE_NOW)).toBeNull();
    expect(computeRemainingTimePercent("2026-12-28T10:00:00.000Z", 300, BASE_NOW)).toBe(0);
    expect(computeRemainingTimePercent("2026-12-29T12:00:00.000Z", 300, BASE_NOW)).toBe(100);
  });

  it("classifies pace labels with inclusive +/-5% steady boundary", () => {
    expect(paceLabelText(computePaceKind(55.1, 50), "ko")).toBe("여유 있음");
    expect(paceLabelText(computePaceKind(55, 50), "ko")).toBe("적정 속도");
    expect(paceLabelText(computePaceKind(45, 50), "ko")).toBe("적정 속도");
    expect(paceLabelText(computePaceKind(44.9, 50), "ko")).toBe("빠른 소진");
    expect(computePaceKind(null, 50)).toBeNull();
    expect(computePaceKind(70, null)).toBeNull();
  });

  it("flags low remaining strictly against 100 - warnPercent and excludes 0%", () => {
    expect(isLowRemaining(15, 85)).toBe(true);
    expect(isLowRemaining(16, 85)).toBe(false);
    expect(isLowRemaining(0, 85)).toBe(false);
    expect(isLowRemaining(null, 85)).toBe(false);
  });
});

describe("usage overlay grouping and stale banners", () => {
  it("handles 0, 1, and 2+ accounts per provider and orders active account first", () => {
    expect(
      groupUsageLimitProviders([], { hostFilter: "", providerFilter: "", nowMs: BASE_NOW }),
    ).toEqual([]);

    const singleData: RateLimitsResponse = {
      windows: [makeWindow({ provider: "codex", accountId: "c1", accountLabel: "단일 계정" })],
      warnPercent: 85,
      billing: { codex: "subscription" },
    };
    const single = groupUsageLimitProviders(
      [{ hostId: "h1", hostName: "집 Mac", data: singleData }],
      { hostFilter: "", providerFilter: "", nowMs: BASE_NOW },
    );
    expect(single).toHaveLength(1);
    expect(single[0]?.accounts).toHaveLength(1);

    const multiData: RateLimitsResponse = {
      windows: [
        makeWindow({
          provider: "claude",
          accountId: "a1",
          accountLabel: "첫 계정",
          usedPercent: 20,
        }),
        makeWindow({
          provider: "claude",
          accountId: "a2",
          accountLabel: "회사 계정",
          usedPercent: 90,
        }),
      ],
      warnPercent: 80,
      billing: { claude: "subscription" },
    };
    const multi = groupUsageLimitProviders(
      [{ hostId: "h1", hostName: "집 Mac", data: multiData }],
      { hostFilter: "", providerFilter: "", activeAccountId: "a2", nowMs: BASE_NOW },
    );
    expect(multi[0]?.accounts[0]?.accountId).toBe("a2");
    expect(multi[0]?.accounts[1]?.accountId).toBe("a1");
  });

  it("collects unique stale host labels and suppresses banner when offline", () => {
    const staleInput: MultiHostLimitsInput = {
      hostId: "mini",
      hostName: "사무실 Mac mini",
      data: {
        windows: [makeWindow({ stale: true, status: "stale" })],
        warnPercent: 85,
        billing: { claude: "subscription" },
      },
    };
    const groups = groupUsageLimitProviders([staleInput], {
      hostFilter: "",
      providerFilter: "",
      nowMs: BASE_NOW,
    });
    expect(collectStaleUsageTargets(groups, false)).toEqual(["사무실 Mac mini"]);
    expect(collectStaleUsageTargets(groups, true)).toEqual([]);
  });
});

describe("NaraUsageOverlay rendering contract", () => {
  it("hides pace tick when windowMinutes is missing and hides badge+tick when resetsAt is missing", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac",
        hostName: "집 Mac",
        data: {
          windows: [
            makeWindow({ windowId: "both", label: "둘 다 있음", usedPercent: 20 }),
            makeWindow({
              windowId: "no-window-min",
              label: "창 길이 없음",
              windowMinutes: null,
              usedPercent: 30,
            }),
            makeWindow({
              windowId: "no-reset",
              label: "초기화 없음",
              resetsAt: null,
              windowMinutes: 300,
              usedPercent: 40,
            }),
          ],
          warnPercent: 80,
          billing: { claude: "subscription" },
        },
      },
    ];

    render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={inputs}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        nowMs={BASE_NOW}
      />,
    );

    const cards = screen.getAllByTestId("usage-limit-card");
    expect(cards).toHaveLength(3);

    const both = cards[0];
    expect(both?.querySelector('[data-testid="usage-reset-badge"]')).not.toBeNull();
    expect(both?.querySelector('[data-testid="usage-pace-tick"]')).not.toBeNull();
    expect(both?.querySelector('[data-testid="usage-pace-label"]')?.textContent).toBe("여유 있음");

    const noWindowMin = cards[1];
    expect(noWindowMin?.querySelector('[data-testid="usage-reset-badge"]')).not.toBeNull();
    expect(noWindowMin?.querySelector('[data-testid="usage-pace-tick"]')).toBeNull();
    expect(noWindowMin?.querySelector('[data-testid="usage-pace-label"]')).toBeNull();

    const noReset = cards[2];
    expect(noReset?.querySelector('[data-testid="usage-reset-badge"]')).toBeNull();
    expect(noReset?.querySelector('[data-testid="usage-pace-tick"]')).toBeNull();
    expect(noReset?.querySelector('[data-testid="usage-pace-label"]')).toBeNull();
  });

  it("collapses secondary accounts into accordion and displays stale banner", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac",
        hostName: "집 Mac",
        data: {
          windows: [
            makeWindow({ accountId: "a1", accountLabel: "내 계정", usedPercent: 30 }),
            makeWindow({
              accountId: "a2",
              accountLabel: "예비 계정",
              windowId: "weekly",
              label: "이번 주",
              usedPercent: 91,
              stale: true,
              status: "stale",
            }),
          ],
          warnPercent: 80,
          billing: { claude: "subscription" },
        },
      },
    ];

    render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={inputs}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        nowMs={BASE_NOW}
      />,
    );

    const toggle = screen.getByTestId("usage-account-accordion-toggle");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.textContent).toContain("예비 계정");
    expect(toggle.textContent).toContain("곧 차요");
    expect(toggle.textContent).toContain("9% 남음");

    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getAllByTestId("usage-limit-card")).toHaveLength(2);

    const staleBanner = screen.getByTestId("usage-stale-banner");
    expect(staleBanner.textContent).toContain("집 Mac");
    expect(staleBanner.className).toContain("bg-[var(--ambs)]");
    expect(staleBanner.className).toContain("text-[var(--amb)]");
  });

  it("supports mobile bottom-sheet filter toggle dot and cost/tokens tabs", () => {
    const onTabChange = vi.fn();
    const { rerender } = render(
      <NaraUsageOverlay
        open
        isMobile
        onClose={vi.fn()}
        limitsInputs={[]}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="limits"
        onTabChange={onTabChange}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter="mac"
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        report={makeReport()}
        nowMs={BASE_NOW}
      />,
    );

    expect(screen.getByTestId("usage-overlay").getAttribute("data-mobile")).toBe("true");
    expect(screen.getByTestId("usage-mobile-filter-dot")).toBeTruthy();
    expect(screen.queryByTestId("usage-mobile-filters")).toBeNull();
    fireEvent.click(screen.getByTestId("usage-mobile-filter-toggle"));
    expect(screen.getByTestId("usage-mobile-filters")).toBeTruthy();

    fireEvent.click(screen.getByTestId("usage-tab-cost"));
    expect(onTabChange).toHaveBeenCalledWith("cost");

    rerender(
      <NaraUsageOverlay
        open
        isMobile
        onClose={vi.fn()}
        limitsInputs={[]}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="tokens"
        onTabChange={onTabChange}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        report={makeReport()}
        nowMs={BASE_NOW}
      />,
    );

    expect(screen.getByTestId("usage-tokens-panel").textContent).toContain("4.5만");
    expect(screen.getByTestId("usage-tokens-panel").textContent).toContain("입력");
  });

  it("closes open filter menu on Escape before closing overlay", () => {
    const onClose = vi.fn();
    render(
      <NaraUsageOverlay
        open
        onClose={onClose}
        limitsInputs={[]}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        nowMs={BASE_NOW}
      />,
    );

    const hostFilterBtn = screen.getByTestId("usage-filter-host");
    fireEvent.click(hostFilterBtn);
    expect(hostFilterBtn.getAttribute("aria-expanded")).toBe("true");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(hostFilterBtn.getAttribute("aria-expanded")).toBe("false");
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("renders BrandLogo inside mkl ring wrapper while keeping img data-slot", () => {
    const { container } = render(<BrandLogo size={24} />);
    const mark = container.querySelector('[data-slot="brand-mark"]');
    const img = container.querySelector('img[data-slot="brand-logo"]');
    expect(mark).not.toBeNull();
    expect(mark?.classList.contains("nara-brand-mark")).toBe(true);
    expect(img?.getAttribute("width")).toBe("24");
    expect(img?.getAttribute("height")).toBe("24");
  });
});
