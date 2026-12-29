import {
  type BillingMode,
  type BudgetStatus,
  BudgetsResponse,
  RateLimitsResponse,
  SessionUsage,
  type SetupStatus,
  type UsageBreakdownQuery,
  UsageBreakdownResponse,
  type UsageQuery,
  UsageReport,
  type UsageSettings,
  UsageSettingsResponse,
  type UsageTotals,
} from "@codeden/contracts";
import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { serverOrigin, useClient } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { providerUsageLimitsKey } from "@/lib/api/provider-accounts-api";
import { setupKey } from "@/lib/queries";
import { localToday, localTzOffsetMinutes, shiftDay } from "./format";
import { mockUsageApi } from "./mock-data";

/** The `/api/usage` endpoints (§12.6). */
export interface UsageApi {
  report(q: UsageQuery): Promise<UsageReport>;
  breakdown(q: UsageBreakdownQuery): Promise<UsageBreakdownResponse>;
  session(sessionId: string, conversationId?: string | null): Promise<SessionUsage>;
  limits(): Promise<RateLimitsResponse>;
  fetchNewTaskHeadroom(projectId: string): Promise<RateLimitsResponse>;
  budgets(): Promise<BudgetsResponse>;
  settings(): Promise<UsageSettingsResponse>;
  saveSettings(settings: UsageSettings): Promise<UsageSettingsResponse>;
  /** URL of the CSV export for a query (downloaded by the browser with the auth cookie). */
  csvUrl(q: UsageQuery): string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const VALID_RATE_LIMIT_STATUSES = new Set([
  "ok",
  "warning",
  "limited",
  "restricted",
  "stale",
  "expired",
  "unknown",
]);

export function normalizeRateLimitsResponse(raw: unknown): unknown {
  if (!isRecord(raw) || !Array.isArray(raw.windows)) return raw;
  return {
    ...raw,
    windows: raw.windows.map((entry) => {
      if (!isRecord(entry)) return entry;
      const next: Record<string, unknown> = { ...entry };
      const rawStatus = typeof entry.status === "string" ? entry.status.trim().toLowerCase() : "";
      if (VALID_RATE_LIMIT_STATUSES.has(rawStatus)) {
        next.status = rawStatus;
        if (rawStatus === "expired" || rawStatus === "stale") {
          next.stale = true;
        }
      } else {
        next.status = "unknown";
      }
      if ("accountId" in next) {
        const rawAccountId = typeof next.accountId === "string" ? next.accountId.trim() : "";
        if (rawAccountId.length === 0 || rawAccountId.length > 80) {
          delete next.accountId;
        } else {
          next.accountId = rawAccountId;
        }
      }
      return next;
    }),
  };
}

function queryString(q: UsageQuery): string {
  const params = new URLSearchParams();
  for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== "") params.set(k, String(v));
  return params.toString();
}

function breakdownQueryString(q: UsageBreakdownQuery): string {
  const params = new URLSearchParams();
  for (const [k, v] of Object.entries(q)) if (v !== undefined && v !== "") params.set(k, String(v));
  return params.toString();
}

export function createHttpUsageApi(origin: string): UsageApi {
  const http = createFetcher(origin);
  const enc = encodeURIComponent;
  return {
    report: (q) => http.get(`/usage/report?${queryString(q)}`, (v) => UsageReport.parse(v)),
    breakdown: (q) =>
      http.get(`/usage/breakdown?${breakdownQueryString(q)}`, (v) =>
        UsageBreakdownResponse.parse(v),
      ),
    session: (id, conversationId) => {
      const conv = conversationId?.trim();
      const suffix = conv ? `?conversationId=${enc(conv)}` : "";
      return http.get(`/usage/sessions/${enc(id).replaceAll("%3A", ":")}${suffix}`, (v) => {
        const usage = SessionUsage.parse(
          isRecord(v) && v.contextUsage === null ? { ...v, contextUsage: undefined } : v,
        );
        if (usage.sessionId !== id) throw new Error("session_usage_id_mismatch");
        return usage;
      });
    },
    limits: () =>
      http.get("/usage/limits", (v) => RateLimitsResponse.parse(normalizeRateLimitsResponse(v))),
    fetchNewTaskHeadroom: (projectId) => {
      const qs = new URLSearchParams({ headroom: "new_task", projectId }).toString();
      return http.get(`/usage/limits?${qs}`, (v) =>
        RateLimitsResponse.parse(normalizeRateLimitsResponse(v)),
      );
    },
    budgets: () => http.get("/usage/budgets", (v) => BudgetsResponse.parse(v)),
    settings: () => http.get("/usage/settings", (v) => UsageSettingsResponse.parse(v)),
    saveSettings: (settings) =>
      http.call("PUT", "/usage/settings", settings, (v) => UsageSettingsResponse.parse(v)),
    csvUrl: (q) => `${origin}/api/usage/export.csv?${queryString(q)}`,
  };
}

let httpApi: UsageApi | undefined;

/** The usage API for the active client (the mock client gets generated sample data). */
export function useUsageApi(): UsageApi {
  const client = useClient();
  if (client.kind === "mock") return mockUsageApi;
  httpApi ??= createHttpUsageApi(serverOrigin);
  return httpApi;
}

export const usageKeys = {
  all: ["usage"] as const,
  report: (q: UsageQuery) => ["usage", "report", q] as const,
  breakdown: (q: UsageBreakdownQuery) => ["usage", "breakdown", q] as const,
  sessions: ["usage", "session"] as const,
  session: (id: string, conversationId?: string | null) => {
    const conv = conversationId?.trim();
    return conv ? (["usage", "session", id, conv] as const) : (["usage", "session", id] as const);
  },
  project: (id: string) => ["usage", "project", id] as const,
  limits: providerUsageLimitsKey,
  budgets: ["usage", "budgets"] as const,
  settings: ["usage", "settings"] as const,
};

export function useUsageReport(q: UsageQuery | null, enabled = true) {
  const api = useUsageApi();
  return useQuery({
    queryKey: q ? usageKeys.report(q) : ["usage", "report", "none"],
    queryFn: () => api.report(q as UsageQuery),
    enabled: q !== null && enabled,
    placeholderData: (prev) => prev,
    staleTime: 30_000,
  });
}

export function useUsageBreakdown(q: UsageBreakdownQuery | null) {
  const api = useUsageApi();
  return useQuery({
    queryKey: q ? usageKeys.breakdown(q) : ["usage", "breakdown", "none"],
    queryFn: () => api.breakdown(q as UsageBreakdownQuery),
    enabled: q !== null,
    placeholderData: (prev) => prev,
    staleTime: 30_000,
  });
}

type SessionUsageReading = SessionUsage & { contextStale?: true };

export function useSessionUsage(sessionId: string | undefined, conversationId?: string | null) {
  const api = useUsageApi();
  return useQuery<SessionUsageReading>({
    queryKey: usageKeys.session(sessionId ?? "", conversationId),
    queryFn: async ({ client, queryKey }) => {
      const current = await api.session(sessionId ?? "", conversationId);
      if (current.sessionId !== sessionId) throw new Error("session_usage_id_mismatch");
      if (current.contextUsage != null) return current;
      const previous = client.getQueryData<SessionUsage>(queryKey);
      if (previous?.sessionId !== sessionId || previous?.contextUsage == null) {
        return current;
      }
      return { ...current, contextUsage: previous.contextUsage, contextStale: true };
    },
    enabled: Boolean(sessionId),
    staleTime: 10_000,
  });
}

interface ProjectSpend {
  readonly today: UsageTotals;
  readonly week: UsageTotals;
  readonly month: UsageTotals;
  readonly days: readonly { readonly day: string; readonly costUsd: number }[];
  readonly topModel: string | null;
  readonly budgets: readonly BudgetStatus[];
  readonly billing: Record<string, BillingMode>;
}

export async function loadProjectSpend(
  api: Pick<UsageApi, "report" | "budgets">,
  projectId: string,
): Promise<ProjectSpend> {
  const to = localToday();
  const tzOffsetMinutes = localTzOffsetMinutes();
  const since = (from: string) => api.report({ from, to, projectId, tzOffsetMinutes });
  const [today, week, month, chart, { budgets }] = await Promise.all([
    since(to),
    since(shiftDay(to, -6)),
    since(`${to.slice(0, 8)}01`),
    since(shiftDay(to, -13)),
    api.budgets(),
  ]);
  const [top] = (month.series.model ?? []).toSorted(
    (a, b) => b.costUsd - a.costUsd || b.tokens - a.tokens,
  );
  return {
    today: today.totals,
    week: week.totals,
    month: month.totals,
    days: chart.days.map((day, i) => ({
      day,
      costUsd: (chart.series.provider ?? []).reduce((sum, s) => sum + (s.dailyCostUsd[i] ?? 0), 0),
    })),
    topModel: top?.label ?? null,
    budgets: budgets.filter((b) => b.budget.projectId === projectId && b.budget.enabled),
    billing: month.billing,
  };
}

export function useProjectSpend(projectId: string) {
  const api = useUsageApi();
  return useQuery({
    queryKey: usageKeys.project(projectId),
    queryFn: () => loadProjectSpend(api, projectId),
    staleTime: 30_000,
  });
}

function refreshDelay(data: RateLimitsResponse | undefined) {
  return (data?.summary?.refreshAfterSeconds ?? 60) * 1000;
}

export function useRateLimits(enabled = true) {
  const api = useUsageApi();
  return useQuery({
    queryKey: usageKeys.limits,
    queryFn: () => api.limits(),
    enabled,
    staleTime: (query) => refreshDelay(query.state.data),
    refetchInterval: (query) => refreshDelay(query.state.data),
    refetchIntervalInBackground: false,
    retry: false,
  });
}

const hostRefreshInFlight = new WeakMap<QueryClient, Promise<SetupStatus>>();

export function useRefreshHostRateLimits() {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => {
      const existing = hostRefreshInFlight.get(queryClient);
      if (existing) return existing;
      const run = (async () => {
        const next = await client.getSetupStatus({ refresh: true });
        queryClient.setQueryData(setupKey, next);
        await queryClient.refetchQueries(
          { queryKey: usageKeys.limits, exact: true },
          { throwOnError: true },
        );
        return next;
      })().finally(() => {
        if (hostRefreshInFlight.get(queryClient) === run) {
          hostRefreshInFlight.delete(queryClient);
        }
      });
      hostRefreshInFlight.set(queryClient, run);
      return run;
    },
  });
}

export function useBudgets() {
  const api = useUsageApi();
  return useQuery({ queryKey: usageKeys.budgets, queryFn: () => api.budgets() });
}

export function useUsageSettings() {
  const api = useUsageApi();
  return useQuery({ queryKey: usageKeys.settings, queryFn: () => api.settings() });
}

/** Save usage settings and refresh everything priced or budgeted from them. */
export function useSaveUsageSettings() {
  const api = useUsageApi();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (settings: UsageSettings) => api.saveSettings(settings),
    onSuccess: (data) => {
      queryClient.setQueryData(usageKeys.settings, data);
      void queryClient.invalidateQueries({ queryKey: usageKeys.all });
    },
  });
}
