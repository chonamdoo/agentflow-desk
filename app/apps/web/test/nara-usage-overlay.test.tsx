import type { RateLimitsResponse, RateLimitWindow, UsageReport } from "@codeden/contracts";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  collectStaleUsageTargets,
  computeAccountReportGroups,
  computePaceKind,
  computeProviderReportGroups,
  computeRemainingTimePercent,
  computeSidebarUsageAlert,
  groupUsageLimitProviders,
  isLowRemaining,
  type MultiHostLimitsInput,
  NaraUsageOverlay,
  paceLabelText,
} from "@/components/nara";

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
      displayOutputTokens: 3000,
      totalTokens: 45_000,
      unknownTokenTurns: 0,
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
      displayOutputTokens: 2000,
      totalTokens: 36_000,
      unknownTokenTurns: 0,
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
          unknownTokenTurns: 0,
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
          unknownTokenTurns: 0,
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
    expect(computeRemainingTimePercent("2026-12-28T10:00:00.000Z", 300, BASE_NOW)).toBeNull();
    expect(computeRemainingTimePercent("2026-12-28T12:00:00.000Z", 300, BASE_NOW)).toBeNull();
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
    expect(both?.querySelector('[data-testid="usage-pace-label"]')).toBeNull();

    const noWindowMin = cards[1];
    expect(noWindowMin?.querySelector('[data-testid="usage-reset-badge"]')).not.toBeNull();
    expect(noWindowMin?.querySelector('[data-testid="usage-pace-tick"]')).toBeNull();
    expect(noWindowMin?.querySelector('[data-testid="usage-pace-label"]')).toBeNull();

    const noReset = cards[2];
    expect(noReset?.querySelector('[data-testid="usage-reset-badge"]')).toBeNull();
    expect(noReset?.querySelector('[data-testid="usage-pace-tick"]')).toBeNull();
    expect(noReset?.querySelector('[data-testid="usage-pace-label"]')).toBeNull();
  });

  it("shows pace label on mobile rows and hides tick and pace when reset is due", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac",
        hostName: "집 Mac",
        data: {
          windows: [
            makeWindow({ windowId: "active", label: "활성 창", usedPercent: 20 }),
            makeWindow({
              windowId: "past",
              label: "지난 창",
              resetsAt: "2026-12-28T11:00:00.000Z",
              usedPercent: 30,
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
        isMobile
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

    const rows = screen.getAllByTestId("usage-limit-row");
    expect(rows).toHaveLength(2);
    expect(rows[0]?.querySelector('[data-testid="usage-pace-tick"]')).not.toBeNull();
    expect(rows[0]?.querySelector('[data-testid="usage-pace-label"]')?.textContent).toBe(
      "여유 있음",
    );
    expect(rows[1]?.querySelector('[data-testid="usage-reset-badge"]')?.textContent).toBe(
      "초기화 대기 중",
    );
    expect(rows[1]?.querySelector('[data-testid="usage-pace-tick"]')).toBeNull();
    expect(rows[1]?.querySelector('[data-testid="usage-pace-label"]')).toBeNull();
  });

  it("uses token ratios on tokens tab, hides unpriced notice there, and never prints $0.00 for unpriced cost", () => {
    const mixedReport = makeReport({
      totals: {
        ...makeReport().totals,
        costUsd: 0,
        resolvedCostUsd: null,
        costStatus: "unknown",
        unpricedTurns: 3,
      },
      series: {
        provider: [
          {
            key: "claude",
            label: "Claude",
            costUsd: 0,
            estimatedCostUsd: 0,
            tokens: 10_000,
            unknownTokenTurns: 0,
            turns: 1,
            sessions: 1,
            dailyCostUsd: [0, 0],
            dailyTokens: [5_000, 5_000],
          },
          {
            key: "codex",
            label: "Codex",
            costUsd: 0,
            estimatedCostUsd: 0,
            tokens: 30_000,
            unknownTokenTurns: 0,
            turns: 2,
            sessions: 1,
            dailyCostUsd: [0, 0],
            dailyTokens: [15_000, 15_000],
          },
        ],
        model: [
          {
            key: "m1",
            label: "Model A",
            costUsd: 0,
            estimatedCostUsd: 0,
            tokens: 40_000,
            unknownTokenTurns: 0,
            turns: 3,
            sessions: 2,
            dailyCostUsd: [0, 0],
            dailyTokens: [20_000, 20_000],
          },
        ],
        project: [],
        role: [],
        source: [],
      },
    });

    const tokenCards = computeProviderReportGroups(mixedReport, [], "", "tokens");
    expect(tokenCards[0]?.ratio).toBeCloseTo(0.25);
    expect(tokenCards[1]?.ratio).toBeCloseTo(0.75);

    const { rerender } = render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[]}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="tokens"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        report={mixedReport}
        nowMs={BASE_NOW}
      />,
    );

    const tokensPanel = screen.getByTestId("usage-tokens-panel");
    expect(tokensPanel.textContent).not.toContain("가격을 모르는 모델은 합계에서 뺐어요.");
    expect(screen.getAllByTestId("usage-report-ratio-bar")).toHaveLength(2);

    rerender(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[]}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="cost"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        report={mixedReport}
        nowMs={BASE_NOW}
      />,
    );

    const costPanel = screen.getByTestId("usage-cost-panel");
    expect(costPanel.textContent).toContain("가격을 몰라요");
    expect(costPanel.textContent).toContain("가격 모름");
    expect(costPanel.textContent).not.toContain("$0.00");
    expect(costPanel.textContent).toContain("가격을 모르는 모델은 합계에서 뺐어요.");
    expect(screen.queryAllByTestId("usage-report-ratio-bar")).toHaveLength(0);
  });

  it("renders unavailableReason for zero-window accounts and worst status on collapsed accordions", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac",
        hostName: "집 Mac",
        data: {
          summary: {
            refreshAfterSeconds: 60,
            entries: [
              {
                provider: "claude",
                accountId: "a1",
                displayName: "Claude",
                accountLabel: "기본 계정",
                source: "host",
                state: "needs_login",
                remainingPercent: null,
                observedAt: null,
                resetsAt: null,
                windowId: null,
                unavailableReason: "auth_failed",
              },
              {
                provider: "claude",
                accountId: "a2",
                displayName: "Claude",
                accountLabel: "보조 계정",
                source: "account",
                state: "limited",
                remainingPercent: null,
                observedAt: null,
                resetsAt: null,
                windowId: null,
                unavailableReason: "quota endpoint blocked",
              },
            ],
          },
          windows: [],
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

    const primary = screen.getByTestId("usage-account-primary");
    expect(primary.textContent).toContain("로그인 필요");

    const toggle = screen.getByTestId("usage-account-accordion-toggle");
    expect(screen.getByTestId("usage-account-collapsed-status").textContent).toBe("한도 도달");

    fireEvent.click(toggle);
    expect(screen.getByTestId("usage-account-accordion").textContent).toContain(
      "quota endpoint blocked",
    );
  });

  it("treats limited status with partial usedPercent as unknown remaining and worst status", () => {
    const groups = groupUsageLimitProviders(
      [
        {
          hostId: "mac",
          hostName: "집 Mac",
          data: {
            windows: [
              makeWindow({
                accountId: "a1",
                windowId: "5h",
                label: "5시간",
                status: "limited",
                usedPercent: 40,
              }),
              makeWindow({
                accountId: "a1",
                windowId: "weekly",
                label: "주간",
                status: "ok",
                usedPercent: 20,
              }),
            ],
            warnPercent: 80,
            billing: { claude: "subscription" },
          },
        },
      ],
      { hostFilter: "", providerFilter: "", nowMs: BASE_NOW },
    );

    const account = groups[0]?.accounts[0];
    expect(account?.windows[0]?.remainingPercent).toBeNull();
    expect(account?.windows[0]?.statusLabel).toBe("한도 도달");
    expect(account?.statusLabel).toBe("한도 도달");
    expect(account?.statusCritical).toBe(true);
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
            makeWindow({
              accountId: "a3",
              accountLabel: "임박 계정",
              windowId: "5h",
              label: "5시간 세션",
              usedPercent: 91,
              stale: false,
              status: "warning",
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

    const toggles = screen.getAllByTestId("usage-account-accordion-toggle");
    const staleToggle = toggles[0];
    const lowToggle = toggles[1];
    expect(staleToggle?.getAttribute("aria-expanded")).toBe("false");
    expect(staleToggle?.textContent).toContain("예비 계정");
    expect(staleToggle?.textContent).not.toContain("곧 차요");
    expect(staleToggle?.textContent).toContain("새 정보 대기 중");

    expect(lowToggle?.textContent).toContain("임박 계정");
    expect(lowToggle?.textContent).toContain("곧 차요");
    expect(lowToggle?.textContent).toContain("9% 남음");

    if (staleToggle) fireEvent.click(staleToggle);
    expect(staleToggle?.getAttribute("aria-expanded")).toBe("true");
    const cards = screen.getAllByTestId("usage-limit-card");
    expect(cards).toHaveLength(2);
    expect(cards[1]?.textContent).toContain("오래된 값");
    expect(cards[1]?.textContent).toContain("이전 측정 9% 남음 · 91% 사용");
    expect(cards[1]?.querySelector('[data-testid="usage-limit-bar"]')).toBeNull();

    const staleBanner = screen.getByTestId("usage-stale-banner");
    expect(staleBanner.textContent).toContain("집 Mac");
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

  it("prioritizes unmetered state over unavailableReason and localizes fetch_failed and unknown codes", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac",
        hostName: "집 Mac",
        data: {
          summary: {
            refreshAfterSeconds: 60,
            entries: [
              {
                provider: "openai",
                accountId: "u1",
                displayName: "OpenAI",
                accountLabel: "API",
                source: "host",
                state: "unmetered",
                remainingPercent: null,
                observedAt: null,
                resetsAt: null,
                windowId: null,
                unavailableReason: "not_supported",
              },
              {
                provider: "claude",
                accountId: "f1",
                displayName: "Claude",
                accountLabel: "첫 계정",
                source: "host",
                state: "unknown",
                remainingPercent: null,
                observedAt: null,
                resetsAt: null,
                windowId: null,
                unavailableReason: "fetch_failed",
              },
              {
                provider: "claude",
                accountId: "f2",
                displayName: "Claude",
                accountLabel: "둘째 계정",
                source: "account",
                state: "unknown",
                remainingPercent: null,
                observedAt: null,
                resetsAt: null,
                windowId: null,
                unavailableReason: "upstream_timeout_code",
              },
            ],
          },
          windows: [],
          warnPercent: 80,
          billing: { openai: "api", claude: "subscription" },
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

    const openaiGroup = screen
      .getAllByTestId("usage-provider-group")
      .find((el) => el.getAttribute("data-provider") === "openai");
    expect(openaiGroup?.textContent).toContain("한도가 없어요. 쓴 만큼만 잡혀요.");
    expect(openaiGroup?.textContent).not.toContain("한도 조회 미지원");

    const primary = screen.getByTestId("usage-account-primary");
    expect(primary.textContent).toContain("지금은 사용량을 확인할 수 없어요.");
    expect(primary.textContent).not.toContain("fetch_failed");

    const collapsed = screen.getByTestId("usage-account-collapsed-status");
    expect(collapsed.textContent).toBe("아직 몰라요");
    expect(collapsed.textContent).not.toContain("upstream_timeout_code");
  });

  it("prefers login status on collapsed signed-out accounts with stale cached windows and shows login prompt when expanded", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac",
        hostName: "집 Mac",
        data: {
          summary: {
            refreshAfterSeconds: 60,
            entries: [
              {
                provider: "claude",
                accountId: "a1",
                displayName: "Claude",
                accountLabel: "기본 계정",
                source: "host",
                state: "available",
                remainingPercent: 80,
                observedAt: "2026-12-28T11:55:00.000Z",
                resetsAt: "2026-12-28T14:30:00.000Z",
                windowId: "5h",
              },
              {
                provider: "claude",
                accountId: "a2",
                displayName: "Claude",
                accountLabel: "로그아웃 계정",
                source: "account",
                state: "needs_login",
                remainingPercent: null,
                observedAt: "2026-12-28T10:00:00.000Z",
                resetsAt: "2026-12-28T14:30:00.000Z",
                windowId: "5h",
                unavailableReason: "auth_failed",
              },
            ],
          },
          windows: [
            makeWindow({ accountId: "a1", accountLabel: "기본 계정", usedPercent: 20 }),
            makeWindow({
              accountId: "a2",
              accountLabel: "로그아웃 계정",
              usedPercent: 30,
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

    const collapsed = screen.getByTestId("usage-account-collapsed-status");
    expect(collapsed.textContent).toBe("로그인 필요");
    expect(collapsed.textContent).not.toContain("70% 남음");

    fireEvent.click(screen.getByTestId("usage-account-accordion-toggle"));
    expect(screen.getByTestId("usage-account-login-prompt").textContent).toContain(
      "로그인이 필요해요",
    );
  });

  it("shows unpriced label instead of $0.00 when previousTotals is unpriced on cost tab", () => {
    const report = makeReport({
      previousTotals: {
        ...makeReport().previousTotals,
        costUsd: 0,
        resolvedCostUsd: null,
        costStatus: "unknown",
        unpricedTurns: 2,
      },
    });

    render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[]}
        hosts={[{ id: "mac", name: "집 Mac" }]}
        tab="cost"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        report={report}
        nowMs={BASE_NOW}
      />,
    );

    const costPanel = screen.getByTestId("usage-cost-panel");
    expect(costPanel.textContent).toContain("지난주 가격 모름");
    expect(costPanel.textContent).not.toContain("$0.00");
  });

  it("suppresses stale banner and disables mobile refresh during socket-only connection loss", () => {
    render(
      <NaraUsageOverlay
        open
        isMobile
        offline={false}
        connectionLost
        staleErrorTargets={["집 Mac"]}
        onRefreshLimits={vi.fn()}
        onClose={vi.fn()}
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

    expect(screen.getByTestId("usage-connection-notice")).toBeTruthy();
    expect(screen.queryByTestId("usage-stale-banner")).toBeNull();
    expect((screen.getByTestId("usage-refresh-btn") as HTMLButtonElement).disabled).toBe(true);
  });

  it("suppresses connection and stale banners when shell already shows connection banner", () => {
    render(
      <NaraUsageOverlay
        open
        isMobile={false}
        offline
        connectionLost
        hasShellConnectionBanner
        staleErrorTargets={["집 Mac"]}
        onRefreshLimits={vi.fn()}
        onClose={vi.fn()}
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

    expect(screen.queryByTestId("usage-connection-notice")).toBeNull();
    expect(screen.queryByTestId("usage-stale-banner")).toBeNull();
    expect((screen.getByTestId("usage-refresh-btn") as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows clickable retry inside desktop overlay when offline and disables limits retry buttons", () => {
    const onRetryConnection = vi.fn();
    render(
      <NaraUsageOverlay
        open
        isMobile={false}
        offline
        connectionLost
        limitsError
        onRetryConnection={onRetryConnection}
        onRefreshLimits={vi.fn()}
        onClose={vi.fn()}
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

    const retryBtn = screen.getByTestId("usage-connection-retry");
    fireEvent.click(retryBtn);
    expect(onRetryConnection).toHaveBeenCalledTimes(1);
    expect((screen.getByTestId("usage-refresh-btn") as HTMLButtonElement).disabled).toBe(true);
    const errorRetry = screen.getByRole("button", { name: "다시 불러오기" }) as HTMLButtonElement;
    expect(errorRetry.disabled).toBe(true);
  });

  it("shows sidebar usage alert only when near-limit or exhausted and separates sub-1% from zero", () => {
    const healthy: RateLimitsResponse = {
      windows: [makeWindow({ usedPercent: 30, quotaOrigin: "measured", remainingIsZero: false })],
      warnPercent: 85,
      billing: { claude: "subscription" },
    };
    expect(computeSidebarUsageAlert(healthy, BASE_NOW)).toBeNull();

    const staleOnly: RateLimitsResponse = {
      windows: [
        makeWindow({
          usedPercent: 100,
          quotaOrigin: "stale",
          remainingIsZero: null,
          stale: true,
        }),
      ],
      warnPercent: 85,
      billing: { claude: "subscription" },
    };
    expect(computeSidebarUsageAlert(staleOnly, BASE_NOW)).toBeNull();

    const subOne: RateLimitsResponse = {
      windows: [makeWindow({ usedPercent: 99.6, quotaOrigin: "measured", remainingIsZero: false })],
      warnPercent: 85,
      billing: { claude: "subscription" },
    };
    expect(computeSidebarUsageAlert(subOne, BASE_NOW)).toEqual({
      kind: "warning",
      remainingPercent: 0,
      isSubOnePercent: true,
    });

    const zero: RateLimitsResponse = {
      windows: [makeWindow({ usedPercent: 100, quotaOrigin: "zero", remainingIsZero: true })],
      warnPercent: 85,
      billing: { claude: "subscription" },
    };
    expect(computeSidebarUsageAlert(zero, BASE_NOW)).toEqual({
      kind: "exhausted",
      remainingPercent: 0,
      isSubOnePercent: false,
    });

    const expiredReset = new Date(BASE_NOW - 5_000).toISOString();
    const expiredLimitedWithSummary: RateLimitsResponse = {
      windows: [
        makeWindow({
          accountId: "acc-exp",
          status: "limited",
          usedPercent: 100,
          resetsAt: expiredReset,
          quotaOrigin: "zero",
          remainingIsZero: true,
        }),
      ],
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "claude",
            accountId: "acc-exp",
            displayName: "Claude",
            accountLabel: "초기화 지난 계정",
            source: "account",
            state: "limited",
            remainingPercent: 0,
            observedAt: new Date(BASE_NOW - 60_000).toISOString(),
            resetsAt: expiredReset,
            windowId: "5h",
            quotaOrigin: "zero",
          },
        ],
      },
      warnPercent: 85,
      billing: { claude: "subscription" },
    };
    expect(computeSidebarUsageAlert(expiredLimitedWithSummary, BASE_NOW)).toBeNull();

    const windowlessRestricted: RateLimitsResponse = {
      windows: [],
      summary: {
        refreshAfterSeconds: 60,
        entries: [
          {
            provider: "claude",
            accountId: "acc-res",
            displayName: "Claude",
            accountLabel: "제한 계정",
            source: "account",
            state: "restricted",
            remainingPercent: null,
            observedAt: new Date(BASE_NOW - 5_000).toISOString(),
            resetsAt: new Date(BASE_NOW + 3_600_000).toISOString(),
            windowId: null,
          },
        ],
      },
      warnPercent: 85,
      billing: { claude: "subscription" },
    };
    expect(computeSidebarUsageAlert(windowlessRestricted, BASE_NOW)).toEqual({
      kind: "exhausted",
      remainingPercent: 0,
      isSubOnePercent: false,
    });
  });

  it("groups usage report strictly by accountId and isolates unattributed remainder without splitting", () => {
    const report = makeReport({
      hostId: "mac-a",
      byAccount: [
        {
          key: "claude:acc-1",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-1",
          label: "동일 이름",
          totals: { ...makeReport().totals, totalTokens: 15_000, costUsd: 1.0, turns: 1 },
        },
        {
          key: "claude:acc-2",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-2",
          label: "동일 이름",
          totals: { ...makeReport().totals, totalTokens: 10_000, costUsd: 0.5, turns: 1 },
        },
      ],
      dailyByAccount: [
        {
          date: "2026-12-27",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-1",
          label: "동일 이름",
          totals: { ...makeReport().totals, totalTokens: 5_000, costUsd: 0.3, turns: 1 },
        },
        {
          date: "2026-12-28",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-1",
          label: "동일 이름",
          totals: { ...makeReport().totals, totalTokens: 10_000, costUsd: 0.7, turns: 1 },
        },
      ],
    });
    const res = computeAccountReportGroups(report, [], {
      providerFilter: "",
      hostFilter: "",
      fallbackHostId: "mac-a",
      mode: "tokens",
      lang: "ko",
    });
    expect(res.hasAttribution).toBe(true);
    expect(res.cards).toHaveLength(3);
    expect(res.cards[0]?.accountId).toBe("acc-1");
    expect(res.cards[1]?.accountId).toBe("acc-2");
    expect(res.cards[2]?.isUnattributed).toBe(true);
    expect(res.cards[2]?.tokens).toBe(20_000);
    expect(new Set(res.cards.map((card) => card.providerDisplayName))).toEqual(new Set(["Claude"]));

    const noAttr = computeAccountReportGroups(makeReport(), [], {
      providerFilter: "",
      hostFilter: "",
      fallbackHostId: "mac-a",
      mode: "cost",
      lang: "ko",
    });
    expect(noAttr.hasAttribution).toBe(false);
    expect(noAttr.cards).toHaveLength(0);
  });

  it("supports provider/account toggle, shared-pool detail view, retry banner on all tabs, and Esc step-back", () => {
    const onClose = vi.fn();
    const onRetry = vi.fn();
    const onNavigate = vi.fn();
    const limitsInput: MultiHostLimitsInput = {
      hostId: "mac-a",
      hostName: "집 Mac",
      data: {
        hostId: "mac-a",
        warnPercent: 85,
        billing: { claude: "subscription" },
        summary: {
          refreshAfterSeconds: 60,
          entries: [
            {
              hostId: "mac-a",
              provider: "claude",
              accountId: "acc-shared-1",
              displayName: "Claude",
              accountLabel: "공유 계정",
              source: "account",
              state: "available",
              remainingPercent: 0,
              observedAt: "2026-12-28T11:55:00.000Z",
              resetsAt: "2026-12-28T14:30:00.000Z",
              windowId: "5h",
              quotaOrigin: "shared",
              quotaScope: "shared_account_pool",
              sharedPoolId: "mac-a:claude:pool:abc123",
              sharedAccountCount: 2,
              remainingIsZero: false,
            },
          ],
        },
        windows: [
          makeWindow({
            hostId: "mac-a",
            accountId: "acc-shared-1",
            accountLabel: "공유 계정",
            usedPercent: 99.6,
            quotaOrigin: "shared",
            quotaScope: "shared_account_pool",
            sharedPoolId: "mac-a:claude:pool:abc123",
            remainingIsZero: false,
          }),
        ],
      },
    };
    const report = makeReport({
      hostId: "mac-a",
      byAccount: [
        {
          key: "claude:acc-shared-1",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-shared-1",
          label: "공유 계정",
          totals: { ...makeReport().totals, totalTokens: 20_000, costUsd: 1.2, turns: 2 },
        },
      ],
    });

    const { rerender } = render(
      <NaraUsageOverlay
        open
        onClose={onClose}
        limitsInputs={[limitsInput]}
        staleErrorTargets={["집 Mac"]}
        onRefreshLimits={onRetry}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        report={report}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        onNavigate={onNavigate}
        nowMs={BASE_NOW}
      />,
    );

    expect(screen.getByTestId("usage-stale-banner")).toBeTruthy();
    fireEvent.click(screen.getByTestId("usage-stale-retry-btn"));
    expect(onRetry).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("usage-group-account"));
    const accCard = screen.getByTestId("usage-limit-account-card");
    expect(accCard.textContent).toContain("1% 미만 남음");
    expect(accCard.textContent).toContain("공유 한도");

    fireEvent.click(accCard);
    const detail = screen.getByTestId("usage-account-detail");
    expect(detail.textContent).toContain("계정 수로 나누거나 복제하지 않았어요.");
    expect(detail.textContent).toContain("mac-a:claude:pool:abc123");
    expect(detail.textContent).toContain("2만");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("usage-account-detail")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();

    rerender(
      <NaraUsageOverlay
        open
        onClose={onClose}
        limitsInputs={[limitsInput]}
        staleErrorTargets={["집 Mac"]}
        onRefreshLimits={onRetry}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        report={report}
        tab="cost"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        onNavigate={onNavigate}
        nowMs={BASE_NOW}
      />,
    );
    expect(screen.getByTestId("usage-stale-banner")).toBeTruthy();
    expect(screen.getByTestId("usage-report-by-account")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("does not misattribute other host usage into unattributed bucket under hostFilter", () => {
    const mixedReport = makeReport({
      hostId: undefined,
      byAccount: [
        {
          key: "claude:acc-a",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-a",
          label: "Mac A",
          totals: { ...makeReport().totals, totalTokens: 15_000, costUsd: 1.0, turns: 1 },
        },
        {
          key: "claude:acc-b",
          hostId: "mac-b",
          provider: "claude",
          accountId: "acc-b",
          label: "Mac B",
          totals: { ...makeReport().totals, totalTokens: 30_000, costUsd: 1.5, turns: 3 },
        },
      ],
    });
    const filtered = computeAccountReportGroups(mixedReport, [], {
      providerFilter: "",
      hostFilter: "mac-a",
      fallbackHostId: "mac-a",
      mode: "tokens",
      lang: "ko",
    });
    expect(filtered.cards).toHaveLength(1);
    expect(filtered.cards[0]?.accountId).toBe("acc-a");
    expect(filtered.cards.some((c) => c.isUnattributed)).toBe(false);
  });

  it("shows loading and error states in account detail instead of empty copy and calls onRetryReport independently", () => {
    const onRetryReport = vi.fn();
    const limitsInput: MultiHostLimitsInput = {
      hostId: "mac-a",
      hostName: "집 Mac",
      data: {
        hostId: "mac-a",
        warnPercent: 85,
        billing: { claude: "subscription" },
        summary: {
          refreshAfterSeconds: 60,
          entries: [
            {
              hostId: "mac-a",
              provider: "claude",
              accountId: "acc-1",
              displayName: "Claude",
              accountLabel: "내 계정",
              source: "account",
              state: "available",
              remainingPercent: 50,
              observedAt: "2026-12-28T11:55:00.000Z",
              resetsAt: "2026-12-28T14:30:00.000Z",
              windowId: "5h",
              nextFetchAllowedAt: "2099-01-01T00:00:00.000Z",
            },
          ],
        },
        windows: [makeWindow({ hostId: "mac-a", accountId: "acc-1", usedPercent: 50 })],
      },
    };

    const { rerender } = render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[limitsInput]}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        reportLoading
        reportError={false}
        onRetryReport={onRetryReport}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        selectedAccountKey="mac-a::claude::acc-1"
        nowMs={BASE_NOW}
      />,
    );
    expect(screen.getByTestId("usage-account-detail-loading")).toBeTruthy();
    expect(screen.queryByText("선택한 기간에 이 계정의 사용 기록이 없어요.")).toBeNull();

    rerender(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[limitsInput]}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        reportLoading={false}
        reportError
        onRetryReport={onRetryReport}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        selectedAccountKey="mac-a::claude::acc-1"
        nowMs={BASE_NOW}
      />,
    );
    expect(screen.getByTestId("usage-account-detail-error")).toBeTruthy();
    expect(screen.queryByText("선택한 기간에 이 계정의 사용 기록이 없어요.")).toBeNull();
    fireEvent.click(screen.getByTestId("usage-account-detail-retry-btn"));
    expect(onRetryReport).toHaveBeenCalledTimes(1);
  });

  it("excludes expired zero windows when a fresh measured window exists", () => {
    const expiredReset = new Date(BASE_NOW - 5_000).toISOString();
    const futureReset = new Date(BASE_NOW + 3_600_000).toISOString();
    const groups = groupUsageLimitProviders(
      [
        {
          hostId: "mac-a",
          hostName: "집 Mac",
          data: {
            hostId: "mac-a",
            warnPercent: 85,
            billing: { claude: "subscription" },
            summary: {
              refreshAfterSeconds: 60,
              entries: [
                {
                  hostId: "mac-a",
                  provider: "claude",
                  accountId: "acc-exp",
                  displayName: "Claude",
                  accountLabel: "복귀 계정",
                  source: "account",
                  state: "available",
                  remainingPercent: 0,
                  observedAt: new Date(BASE_NOW - 60_000).toISOString(),
                  resetsAt: expiredReset,
                  windowId: "5h",
                  quotaOrigin: "zero",
                },
              ],
            },
            windows: [
              makeWindow({
                hostId: "mac-a",
                accountId: "acc-exp",
                windowId: "5h",
                usedPercent: 100,
                resetsAt: expiredReset,
                quotaOrigin: "zero",
                remainingIsZero: true,
              }),
              makeWindow({
                hostId: "mac-a",
                accountId: "acc-exp",
                windowId: "weekly",
                usedPercent: 20,
                resetsAt: futureReset,
                quotaOrigin: "measured",
              }),
            ],
          },
        },
      ],
      { hostFilter: "", providerFilter: "", nowMs: BASE_NOW, lang: "ko" },
    );
    const acc = groups[0]?.accounts[0];
    expect(acc?.isExhausted).toBe(false);
    expect(acc?.lowestRemainingPercent).toBe(80);
    expect(acc?.quotaOrigin).toBe("measured");
    expect(acc?.statusCritical).toBe(false);
  });

  it("scopes unattributed remainder pricing status to the provider series instead of global totals", () => {
    const report = makeReport({
      hostId: "mac-a",
      totals: {
        ...makeReport().totals,
        costStatus: "partial",
        unpricedTurns: 1,
      },
      series: {
        ...makeReport().series,
        provider: [
          {
            key: "claude",
            label: "Claude",
            costUsd: 1.0,
            resolvedCostUsd: 1.0,
            costStatus: "reported",
            unpricedTurns: 0,
            estimatedCostUsd: 0,
            tokens: 30_000,
            unknownTokenTurns: 3,
            turns: 3,
            sessions: 1,
            dailyCostUsd: [1.0],
            dailyTokens: [30_000],
          },
          {
            key: "codex",
            label: "Codex",
            costUsd: 0,
            resolvedCostUsd: null,
            costStatus: "unknown",
            unpricedTurns: 1,
            estimatedCostUsd: 0,
            tokens: 5_000,
            unknownTokenTurns: 0,
            turns: 1,
            sessions: 1,
            dailyCostUsd: [0],
            dailyTokens: [5_000],
          },
        ],
      },
      byAccount: [
        {
          key: "claude:acc-1",
          hostId: "mac-a",
          provider: "claude",
          accountId: "acc-1",
          label: "계정 1",
          totals: {
            ...makeReport().totals,
            totalTokens: 10_000,
            costUsd: 1.0,
            turns: 1,
            unknownTokenTurns: 1,
            costStatus: "reported",
            unpricedTurns: 0,
          },
        },
      ],
    });
    const res = computeAccountReportGroups(report, [], {
      providerFilter: "",
      hostFilter: "",
      fallbackHostId: "mac-a",
      mode: "cost",
      lang: "ko",
    });
    expect(
      res.cards.filter((c) => c.isUnattributed).map((c) => [c.provider, c.unknownTokenTurns]),
    ).toEqual([
      ["claude", 2],
      ["codex", 0],
    ]);
    const claudeUnattr = res.cards.find((c) => c.provider === "claude" && c.isUnattributed);
    expect(claudeUnattr).toBeTruthy();
    expect(claudeUnattr?.costStatus).not.toBe("unknown");
    expect(claudeUnattr?.unpricedTurns).toBe(0);
    expect(claudeUnattr?.resolvedCostUsd).toBe(0);
  });

  it("avoids empty usage copy when disconnected or when report has not been received", () => {
    const limitsInput: MultiHostLimitsInput = {
      hostId: "mac-a",
      hostName: "집 Mac",
      data: {
        hostId: "mac-a",
        warnPercent: 85,
        billing: { claude: "subscription" },
        summary: {
          refreshAfterSeconds: 60,
          entries: [
            {
              hostId: "mac-a",
              provider: "claude",
              accountId: "acc-1",
              displayName: "Claude",
              accountLabel: "내 계정",
              source: "account",
              state: "available",
              remainingPercent: 50,
              observedAt: "2026-12-28T11:55:00.000Z",
              resetsAt: "2026-12-28T14:30:00.000Z",
              windowId: "5h",
            },
          ],
        },
        windows: [makeWindow({ hostId: "mac-a", accountId: "acc-1", usedPercent: 50 })],
      },
    };
    const { rerender } = render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[limitsInput]}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        offline
        connectionLost
        tab="cost"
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
    expect(screen.getByTestId("usage-cost-unavailable").textContent).toContain("연결이 끊겨");
    expect(screen.queryByText("여기에는 아직 사용 기록이 없어요.")).toBeNull();

    rerender(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[limitsInput]}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        selectedAccountKey="mac-a::claude::acc-1"
        nowMs={BASE_NOW}
      />,
    );
    expect(screen.getByTestId("usage-account-detail-unavailable").textContent).toContain(
      "아직 사용 기록을 받지 못했어요.",
    );
    expect(screen.queryByText("선택한 기간에 이 계정의 사용 기록이 없어요.")).toBeNull();
  });

  it("shows hostReconnect.expired once without a reconnect button when hostOriginExpired is true", () => {
    render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={[]}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        tab="limits"
        onTabChange={vi.fn()}
        range="week"
        onRangeChange={vi.fn()}
        hostFilter=""
        onHostFilterChange={vi.fn()}
        providerFilter=""
        onProviderFilterChange={vi.fn()}
        offline
        hostOriginExpired
        onRetryConnection={vi.fn()}
        nowMs={BASE_NOW}
      />,
    );
    const notice = screen.getByTestId("usage-connection-notice");
    expect(notice.getAttribute("data-state")).toBe("reauth-required");
    expect(notice.textContent).toContain("만료");
    expect(screen.queryByTestId("usage-connection-retry")).toBeNull();
  });

  it("aligns 20% used with 80% left, accessibility label, bar direction, and separates 0%, exhausted, sub-1%, unknown, and stale", () => {
    const inputs: MultiHostLimitsInput[] = [
      {
        hostId: "mac-a",
        hostName: "집 Mac",
        data: {
          hostId: "mac-a",
          warnPercent: 80,
          billing: { claude: "subscription" },
          windows: [
            makeWindow({
              windowId: "5h",
              label: "5시간 세션",
              usedPercent: 20,
              resetsAt: "2026-12-28T15:00:00.000Z",
              windowMinutes: 300,
              quotaOrigin: "measured",
              remainingIsZero: false,
            }),
            makeWindow({
              windowId: "weekly-zero-used",
              label: "이번 주 실측 0%",
              usedPercent: 0,
              resetsAt: "2027-01-04T15:00:00.000Z",
              windowMinutes: 10_080,
              quotaOrigin: "measured",
              remainingIsZero: false,
            }),
            makeWindow({
              windowId: "exhausted",
              label: "소진 창",
              usedPercent: 100,
              resetsAt: "2026-12-28T14:00:00.000Z",
              windowMinutes: 300,
              status: "limited",
              quotaOrigin: "zero",
              remainingIsZero: true,
            }),
            makeWindow({
              windowId: "sub-one",
              label: "1% 미만 창",
              usedPercent: 99.2,
              resetsAt: "2026-12-28T14:00:00.000Z",
              windowMinutes: 300,
              quotaOrigin: "measured",
              remainingIsZero: false,
            }),
            makeWindow({
              windowId: "unknown",
              label: "미확인 창",
              usedPercent: null,
              usedPercentAt: null,
              resetsAt: null,
              windowMinutes: null,
              quotaOrigin: "unknown",
              remainingIsZero: null,
            }),
            makeWindow({
              windowId: "stale",
              label: "오래된 창",
              usedPercent: 62,
              stale: true,
              status: "stale",
              quotaOrigin: "stale",
            }),
            makeWindow({
              windowId: "old-sub-one",
              usedPercent: 99.6,
              remainingIsZero: false,
              stale: true,
              status: "expired",
              resetsAt: "2026-12-28T11:00:00.000Z",
            }),
            makeWindow({
              windowId: "half",
              usedPercent: 20.5,
              usedPercentAt: null,
            }),
          ],
        },
      },
    ];

    render(
      <NaraUsageOverlay
        open
        onClose={vi.fn()}
        limitsInputs={inputs}
        hosts={[{ id: "mac-a", name: "집 Mac" }]}
        report={makeReport({ timezone: "America/New_York" })}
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
    expect(cards).toHaveLength(8);
    expect(cards[6]?.textContent).toContain("초기화 후 미확인");
    expect(cards[6]?.textContent).not.toContain("100% 사용");
    expect(cards[6]?.querySelector('[data-testid="usage-limit-bar"]')).toBeNull();
    expect(cards[7]?.textContent).toContain("80% 남음");
    expect(cards[7]?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "20% 사용",
    );
    expect(cards[7]?.querySelector("time")).toBeNull();
    const [provider] = groupUsageLimitProviders(inputs, {
      hostFilter: "",
      providerFilter: "",
      nowMs: BASE_NOW,
      lang: "ko",
    });
    expect(provider?.accounts[0]).toMatchObject({ isExhausted: true, isSubOnePercent: false });

    const measured = cards[0];
    expect(measured?.textContent).toContain("80% 남음");
    expect(measured?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "20% 사용",
    );
    const measuredBar = measured?.querySelector('[data-testid="usage-limit-bar"]');
    expect(measuredBar?.getAttribute("aria-label")).toContain("80% 남음(20% 사용)");
    expect(measuredBar?.getAttribute("aria-label")).toContain("막대 방향 남음");
    expect(measuredBar?.getAttribute("aria-label")).toContain(
      "초기화까지 남은 시간 60%(호출량 아님)",
    );
    expect(measured?.querySelector('[data-testid="usage-time-ratio"]')?.textContent).toContain(
      "호출량 아님",
    );
    expect(measured?.querySelector('[data-testid="usage-reset-instant"]')?.textContent).toContain(
      "UTC",
    );
    expect(measured?.textContent).not.toContain("서버 시간대 기준");
    expect(measured?.textContent).not.toContain("UTC-5");

    const realZeroUsed = cards[1];
    expect(realZeroUsed?.textContent).toContain("100% 남음");
    expect(realZeroUsed?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "0% 사용",
    );
    expect(
      realZeroUsed?.querySelector('[data-testid="usage-quota-origin-badge"]')?.textContent,
    ).toBe("실측 한도");

    const exhausted = cards[2];
    expect(exhausted?.textContent).toContain("0% 남음");
    expect(exhausted?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "100% 사용",
    );
    expect(
      exhausted?.querySelector('[data-testid="usage-limit-bar"]')?.getAttribute("aria-label"),
    ).toContain("소진됨");

    const subOne = cards[3];
    expect(subOne?.textContent).toContain("1% 미만 남음");
    expect(subOne?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "99% 초과 사용",
    );
    const subOneFill = subOne?.querySelector('[data-testid="usage-limit-bar"] > div > div');
    expect(subOneFill?.getAttribute("style")).toContain("width: 1%");

    const unknown = cards[4];
    expect(unknown?.textContent).toContain("확인 안 됨");
    expect(unknown?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "측정 기록 없음 (0% 아님)",
    );
    expect(unknown?.querySelector('[data-testid="usage-limit-bar"]')).toBeNull();

    const stale = cards[5];
    expect(stale?.textContent).toContain("오래된 값");
    expect(stale?.querySelector('[data-testid="usage-used-pair"]')?.textContent).toBe(
      "이전 측정 38% 남음 · 62% 사용",
    );
    expect(stale?.querySelector('[data-testid="usage-limit-bar"]')).toBeNull();
  });
});
