import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DecisionCardHeader } from "@/components/ui/decision-card";
import {
  DecisionMetricsProvider,
  DecisionMetricsSummaryPanel,
} from "@/components/ui/decision-metrics-summary";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import {
  type DecisionMetricsSummary,
  getDecisionMetricsSummary,
} from "@/lib/api/decision-metrics-api";
import { ApiRequestError, type Fetcher } from "@/lib/api/http";
import { useLocaleStore } from "@/stores/locale";

const FULL_SUMMARY: DecisionMetricsSummary = {
  cardCount: 12,
  claimsTotal: 40,
  claimsGrounded: 34,
  unverifiedCount: 6,
  unverifiedPerCard: 0.5,
  evidenceDropped: 3,
  codes: { file_not_found: 4, line_out_of_range: 2 },
  kinds: { file_excerpt: 20, command_output: 10 },
  kindsTotal: 30,
  commandOutputCount: 10,
  commandOutputRatio: 0.3333,
  selectedCount: 10,
  recommendedSelectedCount: 8,
  recommendedMatchCount: 6,
  recommendedMatchRate: 0.75,
};

const EMPTY_SUMMARY: DecisionMetricsSummary = {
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

function renderWithProviders(
  ui: ReactNode,
  getSummary: CodeDenClient["decisionMetrics"]["getSummary"],
) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const client = {
    decisionMetrics: { getSummary },
  } as unknown as CodeDenClient;
  return render(
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client}>{ui}</ClientProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  useLocaleStore.setState({ language: "en" });
});

describe("decision-metrics-api contract", () => {
  it("encodes valid query params, validates strict response, and rejects invalid queries", async () => {
    const calls: string[] = [];
    const http: Fetcher = {
      get: async <T,>(path: string, parse: (v: unknown) => T) => {
        calls.push(path);
        return parse(FULL_SUMMARY);
      },
      post: async <T,>(_p: string, _b: unknown, parse: (v: unknown) => T) => parse({}),
      call: async <T,>(_m: string, _p: string, _b?: unknown, parse?: (v: unknown) => T) =>
        (parse ? parse({}) : undefined) as T,
      raw: async () => new Response(null, { status: 200 }),
    };

    const res = await getDecisionMetricsSummary(http, { since: 1700000000000, surface: "session" });
    expect(res.cardCount).toBe(12);
    expect(calls).toEqual(["/decision-metrics/summary?since=1700000000000&surface=session"]);

    await expect(getDecisionMetricsSummary(http, { since: -5 })).rejects.toThrow();
    await expect(
      getDecisionMetricsSummary(http, { surface: "invalid" as "session" }),
    ).rejects.toThrow();
  });
});

describe("DecisionMetricsSummaryPanel and DecisionCardHeader entry", () => {
  it("renders full summary, filters by surface and range, and formats null ratios as No data", async () => {
    const getSummary = vi
      .fn<CodeDenClient["decisionMetrics"]["getSummary"]>()
      .mockResolvedValueOnce(FULL_SUMMARY)
      .mockResolvedValueOnce({
        ...FULL_SUMMARY,
        unverifiedPerCard: null,
        commandOutputRatio: null,
        recommendedMatchRate: null,
        codes: {},
        kinds: {},
      });

    renderWithProviders(<DecisionMetricsSummaryPanel />, getSummary);

    await waitFor(() => {
      expect(screen.getByTestId("decision-metrics-card-count").textContent).toContain("12");
    });
    expect(screen.getByTestId("decision-metrics-grounded").textContent).toContain("34 / 40");
    expect(screen.getByTestId("decision-metrics-recommended-match").textContent).toContain("75%");
    expect(screen.getByTestId("decision-metrics-command-output").textContent).toContain("33%");
    expect(screen.getByTestId("decision-metrics-kinds").textContent).toContain("command_output");
    expect(screen.getByTestId("decision-metrics-codes").textContent).toContain("file_not_found");

    fireEvent.click(screen.getByTestId("decision-metrics-surface-bot"));
    await waitFor(() => {
      expect(getSummary).toHaveBeenCalledTimes(2);
    });
    expect(getSummary.mock.calls[1]?.[0]).toEqual({ surface: "bot" });
    await waitFor(() => {
      expect(screen.getByTestId("decision-metrics-recommended-match").textContent).toContain(
        "No data",
      );
    });
    expect(screen.getByTestId("decision-metrics-command-output").textContent).toContain("No data");
  });

  it("renders empty state when cardCount is 0", async () => {
    const getSummary = vi
      .fn<CodeDenClient["decisionMetrics"]["getSummary"]>()
      .mockResolvedValue(EMPTY_SUMMARY);

    renderWithProviders(<DecisionMetricsSummaryPanel />, getSummary);

    await waitFor(() => {
      expect(screen.getByTestId("decision-metrics-empty")).toBeTruthy();
    });
  });

  it("shows disabled notice and stops further requests on 404 decision_metrics_disabled", async () => {
    const getSummary = vi
      .fn<CodeDenClient["decisionMetrics"]["getSummary"]>()
      .mockRejectedValue(
        new ApiRequestError(404, "decision_metrics_disabled", "Decision metrics are disabled"),
      );

    renderWithProviders(<DecisionMetricsSummaryPanel />, getSummary);

    await waitFor(() => {
      expect(screen.getByTestId("decision-metrics-disabled").textContent).toContain(
        "Metrics are disabled",
      );
    });
    expect(getSummary).toHaveBeenCalledTimes(1);
    expect(
      (screen.getByTestId("decision-metrics-surface-session") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("opens shared metrics dialog from DecisionCardHeader inside DecisionMetricsProvider", async () => {
    const getSummary = vi
      .fn<CodeDenClient["decisionMetrics"]["getSummary"]>()
      .mockResolvedValue(FULL_SUMMARY);

    renderWithProviders(
      <DecisionMetricsProvider>
        <DecisionCardHeader
          evidence={{ unverified: [], unverifiedOverflow: 0 }}
          optionLabelsById={new Map()}
          showProvenance
        />
      </DecisionMetricsProvider>,
      getSummary,
    );

    expect(getSummary).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("decision-metrics-trigger"));

    await waitFor(() => {
      expect(screen.getByTestId("decision-metrics-dialog")).toBeTruthy();
      expect(screen.getByTestId("decision-metrics-card-count").textContent).toContain("12");
    });
  });
});
