import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DecisionMetricsSummaryPanel } from "@/components/ui/decision-metrics-summary";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { useLocaleStore } from "@/stores/locale";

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

describe("DecisionMetricsSummaryPanel and DecisionCardHeader entry", () => {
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
});
