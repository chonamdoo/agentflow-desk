import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TriageReportDialog } from "@/components/automations/triage-report-dialog";
import { ClientProvider } from "@/lib/api";
import type { AutomationsApi, TriageReportWireResult } from "@/lib/api/automations-api";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useLocaleStore } from "@/stores/locale";

const navigateMock = vi.fn();

vi.mock("@tanstack/react-router", () => ({
  useNavigate: () => navigateMock,
}));

function renderDialog(reportTriage: AutomationsApi["reportTriage"]) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const client = {
    automations: { reportTriage },
  } as unknown as CodeDenClient;
  return render(
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client}>
        <TriageReportDialog projectId="proj-1" />
      </ClientProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  navigateMock.mockReset();
  useLocaleStore.setState({ language: "en" });
});

afterEach(() => {
  cleanup();
});

describe("TriageReportDialog", () => {
  it("requires positive issue number and defaults policyAllowStart to false", async () => {
    const reportTriage = vi
      .fn<AutomationsApi["reportTriage"]>()
      .mockResolvedValue({ status: "recorded" });

    renderDialog(reportTriage);

    fireEvent.click(screen.getByTestId("automation-triage-report-trigger"));
    const submit = screen.getByTestId("triage-report-submit") as HTMLButtonElement;
    expect(submit.disabled).toBe(true);

    fireEvent.change(screen.getByTestId("triage-issue-number-input"), { target: { value: "0" } });
    fireEvent.change(screen.getByTestId("triage-summary-input"), {
      target: { value: "Looks ready" },
    });
    expect(submit.disabled).toBe(true);

    fireEvent.change(screen.getByTestId("triage-issue-number-input"), { target: { value: "77" } });
    expect(submit.disabled).toBe(false);
    expect((screen.getByTestId("triage-allow-start-checkbox") as HTMLInputElement).checked).toBe(
      false,
    );

    fireEvent.click(submit);

    await waitFor(() => {
      expect(reportTriage).toHaveBeenCalledWith({
        projectId: "proj-1",
        issueNumber: 77,
        decision: "ready",
        summary: "Looks ready",
        policyAllowStart: false,
      });
    });
  });

  it("handles already_running and capability_unavailable errors cleanly", async () => {
    const alreadyRunning: TriageReportWireResult = {
      status: "already_running",
      workKey: "issue:99",
      existing: makeSession({
        id: "sess-99",
        role: "agent",
        status: "running",
        provider: "claude",
        purpose: "Fix issue",
        workKey: "issue:99",
        projectId: "proj-1",
      }),
      settledCount: 0,
      seq: 11,
    };

    const reportTriage = vi
      .fn<AutomationsApi["reportTriage"]>()
      .mockResolvedValueOnce(alreadyRunning)
      .mockRejectedValueOnce(
        new ApiRequestError(503, "capability_unavailable", "Provider read-only unavailable", {
          capability: "providers.agy_read_only",
          capabilityReason: "disabled",
        }),
      );

    renderDialog(reportTriage);

    fireEvent.click(screen.getByTestId("automation-triage-report-trigger"));
    fireEvent.change(screen.getByTestId("triage-issue-number-input"), { target: { value: "99" } });
    fireEvent.change(screen.getByTestId("triage-summary-input"), {
      target: { value: "Triage ok" },
    });
    fireEvent.click(screen.getByTestId("triage-report-submit"));

    await waitFor(() => {
      expect(reportTriage).toHaveBeenCalledTimes(1);
    });

    fireEvent.click(screen.getByTestId("automation-triage-report-trigger"));
    fireEvent.change(screen.getByTestId("triage-issue-number-input"), { target: { value: "100" } });
    fireEvent.change(screen.getByTestId("triage-summary-input"), {
      target: { value: "Try start" },
    });
    fireEvent.click(screen.getByTestId("triage-allow-start-checkbox"));
    fireEvent.click(screen.getByTestId("triage-report-submit"));

    await waitFor(() => {
      expect(screen.getByTestId("triage-report-error").textContent).toContain(
        "Provider read-only unavailable",
      );
    });
  });
});
