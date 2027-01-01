import type {
  UsageBreakdownQuery,
  UsageBreakdownResponse,
  UsageDimension,
  UsageQuery,
  UsageReport,
  UsageSeries,
  UsageSettings,
  UsageTotals,
} from "@codeden/contracts";
import type { UsageApi } from "./api";

/** Sample usage for the mock client (`VITE_CODEDEN_MOCK=1`): deterministic, never persisted. */

const MODELS = [
  { key: "claude-opus-5-5", provider: "claude", weight: 0.46 },
  { key: "claude-sonnet-5-5", provider: "claude", weight: 0.28 },
  { key: "gpt-5.3-codex", provider: "codex", weight: 0.2 },
  { key: "claude-haiku-5-5", provider: "claude", weight: 0.06 },
];

function days(from: string, to: string): string[] {
  const out: string[] = [];
  for (let d = new Date(`${from}T00:00:00Z`); d.toISOString().slice(0, 10) <= to; ) {
    out.push(d.toISOString().slice(0, 10));
    d.setUTCDate(d.getUTCDate() + 1);
  }
  return out;
}

function daily(day: string, i: number): number {
  const weekday = new Date(`${day}T00:00:00Z`).getUTCDay();
  const base = weekday === 0 || weekday === 6 ? 3 : 11;
  return Math.round((base + ((i * 7919) % 13) * 0.9) * 100) / 100;
}

function series(dayList: string[], parts: { key: string; label: string; weight: number }[]) {
  const total = dayList.map(daily);
  return parts.map((p): UsageSeries => {
    const cost = total.map((t) => Math.round(t * p.weight * 100) / 100);
    return {
      key: p.key,
      label: p.label,
      costUsd: cost.reduce((a, b) => a + b, 0),
      estimatedCostUsd: p.key.startsWith("gpt") ? cost.reduce((a, b) => a + b, 0) : 0,
      tokens: Math.round(cost.reduce((a, b) => a + b, 0) * 410_000),
      unknownTokenTurns: 0,
      turns: Math.round(cost.reduce((a, b) => a + b, 0) * 3),
      sessions: Math.round(cost.reduce((a, b) => a + b, 0) / 2),
      dailyCostUsd: cost,
      dailyTokens: cost.map((c) => Math.round(c * 410_000)),
    };
  });
}

function totals(cost: number): UsageTotals {
  return {
    inputTokens: Math.round(cost * 9_000),
    outputTokens: Math.round(cost * 21_000),
    cacheReadTokens: Math.round(cost * 360_000),
    cacheWriteTokens: Math.round(cost * 20_000),
    reasoningTokens: Math.round(cost * 6_000),
    displayOutputTokens: Math.round(cost * 21_000),
    totalTokens: Math.round(cost * 410_000),
    unknownTokenTurns: 0,
    costUsd: cost,
    estimatedCostUsd: cost * 0.2,
    unpricedTurns: 0,
    turns: Math.round(cost * 3),
    sessions: Math.round(cost / 2),
    cacheHitRate: 0.88,
  };
}

export function mockReport(q: UsageQuery): UsageReport {
  const dayList = days(q.from, q.to);
  const bySeries: Record<UsageDimension, UsageSeries[]> = {
    model: series(
      dayList,
      MODELS.map((m) => ({ ...m, label: m.key })),
    ),
    provider: series(dayList, [
      { key: "claude", label: "Claude", weight: 0.8 },
      { key: "codex", label: "Codex", weight: 0.2 },
    ]),
    project: series(dayList, [
      { key: "p-web", label: "storefront", weight: 0.55 },
      { key: "p-api", label: "payments-api", weight: 0.35 },
      { key: "", label: "No project", weight: 0.1 },
    ]),
    role: series(dayList, [
      { key: "agent", label: "Agent", weight: 0.82 },
      { key: "pm", label: "Project manager", weight: 0.12 },
      { key: "orchestrator", label: "Orchestrator", weight: 0.06 },
    ]),
    source: series(dayList, [
      { key: "user", label: "You", weight: 0.7 },
      { key: "automation", label: "Automations", weight: 0.18 },
      { key: "factory", label: "Factory", weight: 0.12 },
    ]),
  };
  const cost = bySeries.provider.reduce((a, s) => a + s.costUsd, 0);
  return {
    query: q,
    timezone: "UTC",
    days: dayList,
    totals: totals(cost),
    previousTotals: totals(cost * 0.86),
    series: bySeries,
    topSessions: [
      {
        title: "Fix checkout race on retry",
        projectName: "storefront",
        model: "claude-opus-5-5",
        costUsd: 9.12,
        estimated: false,
      },
      {
        title: "Stripe webhook idempotency",
        projectName: "payments-api",
        model: "gpt-5.3-codex",
        costUsd: 6.4,
        estimated: true,
      },
      {
        title: "Nightly security audit",
        projectName: "payments-api",
        model: "claude-sonnet-5-5",
        costUsd: 3.95,
        estimated: false,
      },
    ].map(({ title, projectName, model, costUsd, estimated }, i) => ({
      sessionId: `mock-s${i}`,
      title,
      projectId: null,
      projectName,
      provider: MODELS.find((m) => m.key === model)?.provider ?? model,
      model,
      role: "agent" as const,
      source: i === 2 ? ("automation" as const) : ("user" as const),
      costUsd,
      estimated,
      tokens: Math.round(costUsd * 400_000),
      unknownTokenTurns: 0,
      turns: 12 - i * 3,
      lastAt: new Date().toISOString(),
      pr: null,
    })),
    automations: {
      manualCostUsd: cost * 0.7,
      automationCostUsd: cost * 0.18,
      factoryCostUsd: cost * 0.12,
      byAutomation: [
        { automationId: "a1", name: "Security audit", costUsd: cost * 0.11, sessions: 6 },
        { automationId: "a2", name: "Dependency updates", costUsd: cost * 0.07, sessions: 9 },
      ],
    },
    averages: { perSessionUsd: 2.1, perMergedPrUsd: 6.8, mergedPrs: 11 },
    billing: { claude: "subscription", codex: "subscription" },
    byInitiatorKind: [],
  };
}

export function mockBreakdown(q: UsageBreakdownQuery): UsageBreakdownResponse {
  const afRuns = [
    {
      afRun: "run-checkout-1",
      afTask: "task-checkout-retry",
      projectId: "p-web",
      projectName: "storefront",
      completed: true,
      runState: "DONE",
      inputTokens: 120_000,
      outputTokens: 30_000,
      cacheReadTokens: 90_000,
      cacheWriteTokens: 10_000,
      reasoningTokens: 0,
      totalTokens: 250_000,
      unknownTokenTurns: 0,
      costUsd: 1.42,
      knownCostUsd: 1.42,
      estimatedCostUsd: 1.42,
      unpricedTurns: 0,
      turns: 4,
      sessions: 2,
      cacheHitRate: 0.41,
    },
    {
      afRun: "run-billing-2",
      afTask: "task-webhook-sync",
      projectId: "p-api",
      projectName: "payments-api",
      completed: false,
      runState: "WORKING",
      inputTokens: 80_000,
      outputTokens: 20_000,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      totalTokens: 100_000,
      unknownTokenTurns: 0,
      costUsd: null,
      knownCostUsd: 0,
      estimatedCostUsd: 0,
      unpricedTurns: 1,
      turns: 1,
      sessions: 1,
      cacheHitRate: 0,
    },
  ];
  const afTasks = [
    {
      afRun: "run-checkout-1",
      afTask: "task-checkout-retry",
      afRuns: ["run-checkout-1"],
      projectId: "p-web",
      projectName: "storefront",
      completed: true,
      runs: 1,
      completedRuns: 1,
      inputTokens: 120_000,
      outputTokens: 30_000,
      cacheReadTokens: 90_000,
      cacheWriteTokens: 10_000,
      reasoningTokens: 0,
      totalTokens: 250_000,
      unknownTokenTurns: 0,
      costUsd: 1.42,
      knownCostUsd: 1.42,
      estimatedCostUsd: 1.42,
      unpricedTurns: 0,
      turns: 4,
      sessions: 2,
      cacheHitRate: 0.41,
    },
    {
      afRun: "run-billing-2",
      afTask: "task-webhook-sync",
      afRuns: ["run-billing-2"],
      projectId: "p-api",
      projectName: "payments-api",
      completed: false,
      runs: 1,
      completedRuns: 0,
      inputTokens: 80_000,
      outputTokens: 20_000,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      totalTokens: 100_000,
      unknownTokenTurns: 0,
      costUsd: null,
      knownCostUsd: 0,
      estimatedCostUsd: 0,
      unpricedTurns: 1,
      turns: 1,
      sessions: 1,
      cacheHitRate: 0,
    },
  ];
  return {
    groupBy: q.groupBy ?? "af_run",
    from: q.from,
    to: q.to,
    afRuns,
    afTasks,
    afRunSummary: {
      totalRuns: 2,
      completedRuns: 1,
      totalTasks: 2,
      completedTasks: 1,
      totalTokens: 350_000,
      unknownTokenTurns: 0,
      completedRunTokens: 250_000,
      completedTaskTokens: 250_000,
      tokensPerCompletedRun: 250_000,
      tokensPerCompletedTask: 250_000,
      costUsd: null,
      knownCostUsd: 1.42,
      estimatedCostUsd: 1.42,
      unpricedTurns: 1,
      turns: 5,
      sessions: 3,
    },
  };
}

let settings: UsageSettings = { prices: [], budgets: [], rateLimitWarnPercent: 85, timezone: null };

export const mockUsageApi: UsageApi = {
  report: async (q) => mockReport(q),
  breakdown: async (q) => mockBreakdown(q),
  session: async (sessionId) => ({
    sessionId,
    totals: totals(1.84),
    billing: "subscription",
    turns: [],
    // The checkout transcript's Explore subagent, priced at Sonnet 5.5's list prices.
    subagents: [
      {
        itemId: "ck-explore",
        costUsd: 0.19173,
        costSource: "estimated",
        models: [
          {
            model: "claude-sonnet-5-5",
            label: "Sonnet 5.5",
            inputTokens: 1_240,
            outputTokens: 3_180,
            cacheReadTokens: 412_000,
            cacheWriteTokens: 46_500,
            reasoningTokens: 0,
            costUsd: 0.19173,
            costSource: "estimated",
          },
        ],
      },
    ],
  }),
  limits: async () => ({
    windows: [
      {
        provider: "claude",
        windowId: "5h",
        label: "5-hour window",
        status: "ok",
        usedPercent: 42,
        usedPercentAt: new Date().toISOString(),
        resetsAt: new Date(Date.now() + 2.5 * 3_600_000).toISOString(),
        observedAt: new Date().toISOString(),
        stale: false,
      },
      // Status and reset time only: Claude reported no percentage for this window yet.
      {
        provider: "claude",
        windowId: "weekly",
        label: "Weekly",
        status: "ok",
        usedPercent: null,
        usedPercentAt: null,
        resetsAt: new Date(Date.now() + 4 * 86_400_000).toISOString(),
        observedAt: new Date(Date.now() - 60_000).toISOString(),
        stale: false,
      },
      {
        provider: "claude",
        windowId: "weekly-opus",
        label: "Weekly (Opus)",
        status: "ok",
        usedPercent: 18,
        usedPercentAt: new Date(Date.now() - 20 * 60_000).toISOString(),
        resetsAt: new Date(Date.now() + 4 * 86_400_000).toISOString(),
        observedAt: new Date(Date.now() - 60_000).toISOString(),
        stale: false,
      },
    ],
    warnPercent: settings.rateLimitWarnPercent,
    billing: { claude: "subscription" },
  }),
  fetchNewTaskHeadroom: async () => ({
    windows: [],
    warnPercent: settings.rateLimitWarnPercent,
    billing: { claude: "subscription" },
    headroom: {
      state: "insufficient_data",
      evaluatedAt: new Date().toISOString(),
      recommendedProvider: null,
      candidates: [],
    },
  }),
  budgets: async () => ({ budgets: [] }),
  settings: async () => ({ settings, bundledPrices: [] }),
  saveSettings: async (next) => {
    settings = next;
    return { settings, bundledPrices: [] };
  },
  csvUrl: () => "data:text/csv,timestamp",
};
