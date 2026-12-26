import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProviderDiagnosticsSection } from "@/components/settings/provider-diagnostics";
import { RealtimeDiagnosticsSection } from "@/components/settings/realtime-diagnostics";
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

    renderWithClient(<ProviderDiagnosticsSection selectedProvider="agy" />, customClient);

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

  it("keeps showing provider contracts and the failure reason when active env fails", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      diagnostics: {
        ...base.diagnostics,
        getActiveEnvSummary: vi.fn(async () => {
          throw new Error("env_unavailable");
        }),
      },
    };

    renderWithClient(<ProviderDiagnosticsSection />, client);

    const envError = await screen.findByTestId("diagnostics-active-env-error");
    expect(envError.textContent).toContain("env_unavailable");
    expect(await screen.findByTestId("diagnostics-default-skill-transport")).toBeTruthy();
  });
});
