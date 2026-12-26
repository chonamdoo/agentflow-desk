import type { SnapshotProviderDescriptor } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, renderHook, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useSuggestions } from "@/components/composer/use-suggestions";
import { ProviderDiagnosticsSection } from "@/components/settings/provider-diagnostics";
import { mockUsageApi } from "@/components/usage/mock-data";
import { PricesDialog } from "@/components/usage/prices-dialog";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const FUTURE_PROVIDER: SnapshotProviderDescriptor = {
  id: "future-provider-x",
  displayName: "Future Provider X",
  aliases: ["future-x-alias"],
  installed: true,
  loginCommand: "future-x login",
  loginDeferredToSession: false,
  supportsMultiAccount: true,
  supportsConcurrentMultiAccount: true,
  supportsIndividualLogout: true,
  authModes: ["host_cli_login"],
  models: [],
} as SnapshotProviderDescriptor;

describe("D24 dynamic provider parity across diagnostics, suggestions, and prices", () => {
  it("ProviderDiagnosticsSection discovers future-provider-x from server descriptors without hardcoded fallbacks", async () => {
    const base = createMockClient();
    const getActiveEnvSummary = vi.fn(base.diagnostics.getActiveEnvSummary);
    const getProviderContracts = vi.fn(async () => ({
      knownProviderIds: ["future-provider-x"],
      defaultSkillTransport: "host" as const,
      contracts: [],
    }));
    const client = {
      ...base,
      diagnostics: {
        ...base.diagnostics,
        getActiveEnvSummary,
        getProviderContracts,
      },
    };
    const view = renderWithClient(<ProviderDiagnosticsSection />, client);
    act(() => {
      view.queryClient.setQueryData(snapshotKey, { providers: [FUTURE_PROVIDER] });
    });

    await waitFor(() => {
      expect(getActiveEnvSummary).toHaveBeenCalledWith(
        expect.objectContaining({ provider: "future-provider-x" }),
        expect.anything(),
      );
    });
    const select = (await screen.findByTestId(
      "diagnostics-active-env-provider",
    )) as HTMLSelectElement;
    expect(select.value).toBe("future-provider-x");
    expect([...select.options].map((option) => option.value)).toEqual(["future-provider-x"]);
  });

  it("ProviderDiagnosticsSection renders an empty state and disables refresh when contracts fail and snapshot is empty", async () => {
    const base = createMockClient();
    const getActiveEnvSummary = vi.fn(base.diagnostics.getActiveEnvSummary);
    const getProviderContracts = vi.fn(async () => {
      throw new Error("contracts unavailable");
    });
    const client = {
      ...base,
      diagnostics: {
        ...base.diagnostics,
        getActiveEnvSummary,
        getProviderContracts,
      },
    };
    const view = renderWithClient(<ProviderDiagnosticsSection />, client);
    act(() => {
      view.queryClient.setQueryData(snapshotKey, { providers: [] });
    });

    expect(await screen.findByTestId("diagnostics-active-env-empty")).toBeTruthy();
    expect(screen.queryByTestId("diagnostics-active-env-loading")).toBeNull();
    expect(
      (screen.getByTestId("diagnostics-active-env-refresh") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(getActiveEnvSummary).not.toHaveBeenCalled();
  });

  it("useSuggestions refetches slash commands when snapshot descriptor resolves targetProvider", async () => {
    const base = createMockClient();
    const listProjectSlashCommands = vi.fn(async () => []);
    const client = {
      ...base,
      listProjectSlashCommands,
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: Number.POSITIVE_INFINITY } },
    });
    queryClient.setQueryData(snapshotKey, { providers: [] });

    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>{children}</ClientProvider>
      </QueryClientProvider>
    );

    renderHook(
      () =>
        useSuggestions({ kind: "role", role: "pm", projectId: "proj-1", provider: null }, "/", 1),
      { wrapper },
    );
    expect(listProjectSlashCommands).not.toHaveBeenCalled();

    act(() => {
      queryClient.setQueryData(snapshotKey, { providers: [FUTURE_PROVIDER] });
    });

    await waitFor(() => {
      expect(listProjectSlashCommands).toHaveBeenCalledWith(
        "proj-1",
        "future-provider-x",
        expect.anything(),
      );
    });
  });

  it("PricesDialog defaults to the first snapshot provider and keeps cleared input empty without saving", async () => {
    const saveSpy = vi.spyOn(mockUsageApi, "saveSettings");
    const errorSpy = vi.spyOn(toast, "error");
    const view = renderWithClient(<PricesDialog />, createMockClient());
    act(() => {
      view.queryClient.setQueryData(snapshotKey, { providers: [FUTURE_PROVIDER] });
    });
    fireEvent.click(screen.getByRole("button", { name: /Prices/ }));
    const providerInput = (await screen.findByLabelText("Provider")) as HTMLInputElement;
    expect(providerInput.value).toBe("future-provider-x");

    fireEvent.change(providerInput, { target: { value: "" } });
    expect(providerInput.value).toBe("");

    fireEvent.change(screen.getByLabelText("Model id"), { target: { value: "custom-model" } });
    const saveButton = screen.getByRole("button", { name: "Save price" }) as HTMLButtonElement;
    await waitFor(() => expect(saveButton.disabled).toBe(false));
    fireEvent.click(saveButton);
    expect(saveSpy).not.toHaveBeenCalled();
    expect(errorSpy).toHaveBeenCalledWith("Enter a provider id");
  });
});
