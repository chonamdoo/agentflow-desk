import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TriageReportDialog } from "@/components/automations/triage-report-dialog";
import { ClientProvider } from "@/lib/api";
import type { AutomationsApi } from "@/lib/api/automations-api";
import type { CodeDenClient } from "@/lib/api/client";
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
});
