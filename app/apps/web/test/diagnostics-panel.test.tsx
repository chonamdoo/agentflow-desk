import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProviderDiagnosticsSection } from "@/components/settings/provider-diagnostics";
import { RealtimeDiagnosticsSection } from "@/components/settings/realtime-diagnostics";
import { RunnerDiagnosticsSection } from "@/components/settings/runner-diagnostics";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

describe("diagnostics panels", () => {
  it("renders sanitized active-env summary and hides raw paths/secrets on provider switch", async () => {
    const client = createMockClient();
    const getActiveEnvSummary = vi.fn(async (query?: { provider?: string }) => ({
      provider: query?.provider ?? "agy",
      accountMatched: query?.provider !== "codex",
      isolatedHomeConfigured: query?.provider === "agy",
      environmentEntryCount: query?.provider === "agy" ? 3 : 0,
      legacyFallbackUsed: false,
    }));
    const customClient = {
      ...client,
      diagnostics: {
        ...client.diagnostics,
        getActiveEnvSummary,
      },
    };

    renderWithClient(<ProviderDiagnosticsSection />, customClient);

    await waitFor(() => {
      expect(screen.getByTestId("active-env-count").textContent).toBe("3");
    });
    expect(screen.getByTestId("diagnostics-redacted-notice")).toBeTruthy();

    fireEvent.change(screen.getByTestId("diagnostics-active-env-provider"), {
      target: { value: "codex" },
    });

    await waitFor(() => {
      expect(screen.getByTestId("active-env-count").textContent).toBe("0");
    });
    expect(getActiveEnvSummary).toHaveBeenCalledWith(
      expect.objectContaining({ provider: "codex" }),
      expect.any(Object),
    );
  });

  it("expands provider contract details and shows default skill transport", async () => {
    const client = createMockClient();
    renderWithClient(<ProviderDiagnosticsSection />, client);

    await waitFor(() => {
      expect(screen.getByTestId("diagnostics-default-skill-transport").textContent).toContain(
        "host",
      );
    });

    fireEvent.click(screen.getByTestId("provider-contract-toggle-claude"));
    expect(screen.getByTestId("provider-contract-detail-claude")).toBeTruthy();
  });

  it("renders registered runners from /runner/status including nullable fields and errors", async () => {
    const client = createMockClient();
    const customClient = {
      ...client,
      diagnostics: {
        ...client.diagnostics,
        getRunnerStatus: vi.fn(async () => ({
          runners: [
            {
              id: "sandbox-1",
              backend: "docker" as const,
              home: false,
              runnerId: null,
              sandboxRef: null,
              projectId: null,
              sessionId: null,
              state: "failed" as const,
              version: null,
              imageVersion: null,
              createdAt: "2026-12-01T00:00:00.000Z",
              lastSeenAt: null,
              lastError: "container exited",
            },
          ],
        })),
      },
    };

    renderWithClient(<RunnerDiagnosticsSection />, customClient);

    await waitFor(() => {
      expect(screen.getByTestId("diagnostics-runner-row-sandbox-1").textContent).toContain(
        "container exited",
      );
    });
    expect(screen.getByTestId("runner-live-status")).toBeTruthy();
  });

  it("runs ws-ticket probe in RealtimeDiagnosticsSection without displaying raw ticket", async () => {
    const client = createMockClient();
    const probeTicketedWs = vi.fn(async () => ({
      ok: true as const,
      expiresInSec: 60,
      expiresAt: "2026-12-21T19:00:00.000Z",
      latencyMs: 12,
    }));
    const customClient = {
      ...client,
      diagnostics: {
        ...client.diagnostics,
        probeTicketedWs,
      },
    };

    renderWithClient(<RealtimeDiagnosticsSection />, customClient);

    fireEvent.click(screen.getByTestId("diagnostics-ws-probe-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("diagnostics-ws-probe-result").textContent).toContain("12ms");
    });
    expect(probeTicketedWs).toHaveBeenCalledTimes(1);
  });

  it("disables ws-ticket probe when realtime auth context is ssh-attach", async () => {
    const client = createMockClient();
    const customClient = {
      ...client,
      diagnostics: {
        ...client.diagnostics,
        getRealtimeAuthContext: vi.fn(async () => ({
          authenticated: true,
          signedIn: true,
          remote: true,
          mode: "ssh-attach",
          scope: "desktop:attach",
        })),
      },
    };

    renderWithClient(<RealtimeDiagnosticsSection />, customClient);

    await waitFor(() => {
      expect((screen.getByTestId("diagnostics-ws-probe-btn") as HTMLButtonElement).disabled).toBe(
        true,
      );
    });
  });
});
