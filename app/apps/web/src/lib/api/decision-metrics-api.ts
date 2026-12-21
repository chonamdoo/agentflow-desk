import { z } from "zod";
import type { Fetcher } from "./http";
import { qs } from "./http-features";

export const DecisionMetricsSurfaceSchema = z.enum(["session", "bot", "room"]);
export type DecisionMetricsSurface = z.infer<typeof DecisionMetricsSurfaceSchema>;

export const DecisionMetricsQuerySchema = z.strictObject({
  since: z.number().int().nonnegative().optional(),
  surface: DecisionMetricsSurfaceSchema.optional(),
});
export type DecisionMetricsQuery = z.infer<typeof DecisionMetricsQuerySchema>;

export const DecisionMetricsSummarySchema = z.strictObject({
  cardCount: z.number().int().nonnegative(),
  claimsTotal: z.number().int().nonnegative(),
  claimsGrounded: z.number().int().nonnegative(),
  unverifiedCount: z.number().int().nonnegative(),
  unverifiedPerCard: z.number().nullable(),
  evidenceDropped: z.number().int().nonnegative(),
  codes: z.record(z.string(), z.number().int().nonnegative()),
  kinds: z.record(z.string(), z.number().int().nonnegative()),
  kindsTotal: z.number().int().nonnegative(),
  commandOutputCount: z.number().int().nonnegative(),
  commandOutputRatio: z.number().nullable(),
  selectedCount: z.number().int().nonnegative(),
  recommendedSelectedCount: z.number().int().nonnegative(),
  recommendedMatchCount: z.number().int().nonnegative(),
  recommendedMatchRate: z.number().nullable(),
});
export type DecisionMetricsSummary = z.infer<typeof DecisionMetricsSummarySchema>;

export interface DecisionMetricsApi {
  getSummary(query?: DecisionMetricsQuery, signal?: AbortSignal): Promise<DecisionMetricsSummary>;
}

export const decisionMetricsKeys = {
  all: ["decision-metrics"] as const,
  summary: (query: DecisionMetricsQuery = {}) =>
    ["decision-metrics", "summary", query.surface ?? "all", query.since ?? null] as const,
};

export async function getDecisionMetricsSummary(
  http: Fetcher,
  query: DecisionMetricsQuery = {},
  signal?: AbortSignal,
): Promise<DecisionMetricsSummary> {
  const validated = DecisionMetricsQuerySchema.parse(query);
  const queryString = qs({
    since: validated.since,
    surface: validated.surface,
  });
  return http.get(
    `/decision-metrics/summary${queryString}`,
    (value) => DecisionMetricsSummarySchema.parse(value),
    signal ? { signal } : undefined,
  );
}

export function httpDecisionMetricsApi(http: Fetcher): DecisionMetricsApi {
  return {
    getSummary: (query, signal) => getDecisionMetricsSummary(http, query, signal),
  };
}

export function mockDecisionMetricsApi(): DecisionMetricsApi {
  return {
    async getSummary() {
      return {
        cardCount: 0,
        claimsTotal: 0,
        claimsGrounded: 0,
        unverifiedCount: 0,
        unverifiedPerCard: null,
        evidenceDropped: 0,
        codes: {},
        kinds: {},
        kindsTotal: 0,
        commandOutputCount: 0,
        commandOutputRatio: null,
        selectedCount: 0,
        recommendedSelectedCount: 0,
        recommendedMatchCount: 0,
        recommendedMatchRate: null,
      };
    },
  };
}
