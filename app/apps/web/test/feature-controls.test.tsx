import type { CapabilityState, FeatureStatusResponse } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  GeneralFeatureControls,
  ProviderFeatureControls,
} from "@/components/settings/feature-controls";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeClient(
  opts: {
    capabilities?: Record<string, CapabilityState>;
    featureStatus?: FeatureStatusResponse;
    featureStatusError?: Error;
    updateSettingsError?: Error;
    updateSettingsDelayMs?: number;
  } = {},
) {
  const base = createMockClient();
  let currentFeatureStatus: FeatureStatusResponse = opts.featureStatus ?? {
    schema: 1,
    lspDirectDownload: {
      requested: false,
      effective: false,
      source: "default",
      reason: "disabled",
    },
    claudeForceLivePreflight: {
      requested: false,
      effective: false,
      source: "default",
      reason: null,
    },
    claudeSubscriptionVerificationRequired: true,
  };
  let currentCaps = opts.capabilities ?? {};
  let nextError: Error | undefined = opts.updateSettingsError;
  let featureError: Error | undefined = opts.featureStatusError;

  const getSnapshot = vi.fn(async () => {
    const snap = await base.getSnapshot();
    return {
      ...snap,
      capabilities: {
        schema: 1 as const,
        items: {
          ...snap.capabilities?.items,
          ...currentCaps,
        },
      },
    };
  });

  const getFeatureStatus = vi.fn(async () => {
    if (featureError) throw featureError;
    return currentFeatureStatus;
  });

  const updateSettings = vi.fn(async (patch) => {
    if (opts.updateSettingsDelayMs) {
      await new Promise((resolve) => setTimeout(resolve, opts.updateSettingsDelayMs));
    }
    if (nextError) {
      throw nextError;
    }
    const next = await base.updateSettings(patch);
    if (patch.sessions?.conversationQuote !== undefined) {
      currentCaps = {
        ...currentCaps,
        "sessions.conversation_quote": patch.sessions.conversationQuote
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      };
    }
    if (patch.lsp?.directDownload !== undefined) {
      currentFeatureStatus = {
        ...currentFeatureStatus,
        lspDirectDownload: {
          requested: patch.lsp.directDownload,
          effective: false,
          source: "settings",
          reason: patch.lsp.directDownload ? "lsp_off" : "disabled",
        },
      };
    }
    return next;
  });

  return {
    ...base,
    getSnapshot,
    getFeatureStatus,
    updateSettings,
    setUpdateError(err: Error | undefined) {
      nextError = err;
    },
    setFeatureStatusError(err: Error | undefined) {
      featureError = err;
    },
  };
}

describe("Owner opt-in feature controls (#2371)", () => {
  beforeEach(() => {
    act(() => useLocaleStore.getState().setLanguage("en"));
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it.each([
    [403, "owner_required", "Local owner access required"],
    [409, "release_prerequisite_unmet", "Release prerequisites are not met"],
    [400, "invalid_settings_patch", "Invalid boolean value"],
  ])(
    "preserves last confirmed value, shows toast, and refetches authoritative state on HTTP %i %s",
    async (status, code, message) => {
      const toastSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
      const client = makeClient({
        capabilities: {
          "sessions.approved_recall": { state: "unavailable", reason: "disabled" },
        },
        updateSettingsError: new ApiRequestError(status, code, message),
      });

      renderWithClient(<GeneralFeatureControls />, client);

      const recallToggle = (await screen.findByTestId(
        "feature-toggle-sessions.approvedRecall",
      )) as HTMLButtonElement;
      await waitFor(() => {
        expect(screen.getByTestId("feature-status-sessions.approvedRecall").textContent).toContain(
          "Unavailable",
        );
      });
      const snapsBefore = client.getSnapshot.mock.calls.length;

      fireEvent.click(recallToggle);
      await waitFor(() => {
        expect(client.updateSettings).toHaveBeenCalledTimes(1);
        expect(toastSpy).toHaveBeenCalledWith(expect.any(String), { description: message });
        expect(recallToggle.getAttribute("aria-checked")).toBe("false");
        expect(client.getSnapshot.mock.calls.length).toBeGreaterThan(snapsBefore);
      });
    },
  );

  it("fails closed when feature-status errors even after prior cached success", async () => {
    const client = makeClient({
      featureStatus: {
        schema: 1,
        lspDirectDownload: {
          requested: false,
          effective: false,
          source: "default",
          reason: "disabled",
        },
        claudeForceLivePreflight: {
          requested: true,
          effective: true,
          source: "settings",
          reason: null,
        },
        claudeSubscriptionVerificationRequired: true,
      },
    });

    const { queryClient } = renderWithClient(<ProviderFeatureControls />, client);

    await waitFor(() => {
      expect(
        screen.getByTestId("feature-status-providers.claudeForceLivePreflight").textContent,
      ).toContain("Active");
      expect(
        screen.getByTestId("feature-extra-providers.claudeForceLivePreflight").textContent,
      ).toContain("Mandatory account verification active");
    });

    client.setFeatureStatusError(new ApiRequestError(403, "owner_required", "Owner required"));
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: ["settings", "feature-status"] });
    });

    await waitFor(() => {
      expect(
        screen.getByTestId("feature-status-providers.claudeForceLivePreflight").textContent,
      ).toContain("Status unavailable");
      expect(
        screen.getByTestId("feature-extra-providers.claudeForceLivePreflight").textContent,
      ).toBe("Status unavailable");
    });
  });
});
