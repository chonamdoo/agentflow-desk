import type {
  CapabilityState,
  CapabilityUnavailableReason,
  FeatureSettingReason,
  FeatureStatusResponse,
  LspServerDiscovery,
  NetworkStatus,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodeIntelPanel } from "@/components/lsp/code-intel-panel";
import { LspInstallCard } from "@/components/lsp/install-card";
import { resolveLspServerAvailability } from "@/components/lsp/lsp-api";
import { DeviceQuerySupport } from "@/components/settings/device-query-support";
import {
  formatFeatureReason,
  GeneralFeatureControls,
  ProviderFeatureControls,
} from "@/components/settings/feature-controls";
import { ApiRequestError } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { t } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { useLocaleStore } from "@/stores/locale";
import { createMockWebSocketClass, stubSnapshotFetch } from "./support/realtime";
import { renderWithClient } from "./utils";

function makeServer(over: Partial<LspServerDiscovery> = {}): LspServerDiscovery {
  return {
    language: "swift",
    serverName: "sourcekit-lsp",
    installed: false,
    binaryPath: null,
    compatibility: "not_installed",
    compatibilityReason: null,
    detectedVersion: null,
    requiredRuntime: null,
    runtimeAvailable: true,
    directInstallSupported: true,
    manualGuide: {
      officialUrl: "https://www.swift.org/download/",
      recommendedCommand: "xcode-select --install",
      reason: "Install toolchain",
      rediscoverEndpoint: "/api/lsp/rediscover",
    },
    installState: "not_installed",
    lastInstallError: null,
    ...over,
  };
}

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

  it("renders all 9 opt-in controls, maps missing_dependency sandbox reason, and disables lsp.bridgeEnabled when lsp.manager is unavailable", async () => {
    const client = makeClient({
      capabilities: {
        "lsp.manager": { state: "unavailable", reason: "disabled" },
        "lsp.bridge": { state: "unavailable", reason: "disabled" },
        "sessions.conversation_quote": { state: "unavailable", reason: "disabled" },
        "sessions.approved_recall": { state: "unavailable", reason: "disabled" },
        "bots.memory_restore_review": { state: "unavailable", reason: "disabled" },
        "providers.multi_account_login": { state: "unavailable", reason: "disabled" },
        "providers.agy_read_only": { state: "unavailable", reason: "missing_dependency" },
      },
      featureStatus: {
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
      },
    });
    await client.updateSettings({ providers: { agyReadOnlySandbox: true } });

    renderWithClient(
      <>
        <GeneralFeatureControls />
        <ProviderFeatureControls />
      </>,
      client,
    );

    const expectedKeys = [
      "lsp.enabled",
      "lsp.bridgeEnabled",
      "lsp.directDownload",
      "sessions.conversationQuote",
      "sessions.approvedRecall",
      "bots.memoryRestoreReview",
      "providers.multiAccountLogin",
      "providers.agyReadOnlySandbox",
      "providers.claudeForceLivePreflight",
    ];

    for (const key of expectedKeys) {
      expect(await screen.findByTestId(`feature-toggle-${key}`)).toBeTruthy();
    }

    const bridgeToggle = screen.getByTestId(
      "feature-toggle-lsp.bridgeEnabled",
    ) as HTMLButtonElement;
    expect(bridgeToggle.disabled).toBe(true);

    await waitFor(() => {
      const sandboxStatus = screen.getByTestId(
        "feature-status-providers.agyReadOnlySandbox",
      ).textContent;
      expect(sandboxStatus).toContain("Enabled in settings");
      expect(sandboxStatus).toContain("required runtime or system sandbox is missing");
      expect(
        screen.getByTestId("feature-extra-providers.claudeForceLivePreflight").textContent,
      ).toContain("Mandatory account verification active");
      expect(screen.getByTestId("feature-extra-bots.memoryRestoreReview").textContent).toContain(
        "Forgotten memories remain forgotten by default",
      );
    });

    const allReasons: (CapabilityUnavailableReason | FeatureSettingReason)[] = [
      "disabled",
      "not_built",
      "missing_dependency",
      "unsupported_platform",
      "class_b_off",
      "lsp_off",
      "missing_runtime",
      "release_prerequisite_unmet",
    ];
    for (const reason of allReasons) {
      expect(formatFeatureReason(t, reason).length).toBeGreaterThan(0);
    }
  });

  it("shows unset env-enabled features as checked and writes explicit false on one click for all 5 env-fallback keys", async () => {
    const client = makeClient({
      capabilities: {
        "lsp.manager": { state: "available" },
        "lsp.bridge": { state: "available" },
        "providers.multi_account_login": { state: "available" },
        "providers.agy_read_only": { state: "available" },
      },
      featureStatus: {
        schema: 1,
        lspDirectDownload: {
          requested: true,
          effective: true,
          source: "environment",
          reason: null,
        },
        claudeForceLivePreflight: {
          requested: true,
          effective: true,
          source: "environment",
          reason: null,
        },
        claudeSubscriptionVerificationRequired: true,
      },
    });

    renderWithClient(
      <>
        <GeneralFeatureControls />
        <ProviderFeatureControls />
      </>,
      client,
    );

    const envKeys = [
      "lsp.enabled",
      "lsp.directDownload",
      "providers.multiAccountLogin",
      "providers.agyReadOnlySandbox",
      "providers.claudeForceLivePreflight",
    ] as const;

    await waitFor(() => {
      for (const key of envKeys) {
        const toggle = screen.getByTestId(`feature-toggle-${key}`);
        expect(toggle.getAttribute("aria-checked")).toBe("true");
        expect(screen.getByTestId(`feature-status-${key}`).textContent).toContain(
          "Not set (on via environment)",
        );
      }
    });

    const expectedPatches: Record<(typeof envKeys)[number], Record<string, unknown>> = {
      "lsp.enabled": { lsp: { enabled: false } },
      "lsp.directDownload": { lsp: { directDownload: false } },
      "providers.multiAccountLogin": { providers: { multiAccountLogin: false } },
      "providers.agyReadOnlySandbox": { providers: { agyReadOnlySandbox: false } },
      "providers.claudeForceLivePreflight": { providers: { claudeForceLivePreflight: false } },
    };

    for (const key of envKeys) {
      const toggle = screen.getByTestId(`feature-toggle-${key}`) as HTMLButtonElement;
      await waitFor(() => expect(toggle.disabled).toBe(false));
      fireEvent.click(toggle);
      await waitFor(() => {
        expect(client.updateSettings).toHaveBeenCalledWith(expectedPatches[key]);
      });
    }
  });

  it("refreshes snapshot capabilities and feature-status after toggling and disables sibling switches while pending", async () => {
    const client = makeClient({
      capabilities: {
        "sessions.conversation_quote": { state: "unavailable", reason: "disabled" },
      },
      updateSettingsDelayMs: 60,
    });

    renderWithClient(<GeneralFeatureControls />, client);

    const quoteToggle = (await screen.findByTestId(
      "feature-toggle-sessions.conversationQuote",
    )) as HTMLButtonElement;
    const directToggle = screen.getByTestId(
      "feature-toggle-lsp.directDownload",
    ) as HTMLButtonElement;

    await waitFor(() => {
      expect(screen.getByTestId("feature-status-lsp.directDownload").textContent).toContain(
        "Source: default",
      );
    });
    expect(quoteToggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(quoteToggle);
    await waitFor(() => {
      expect(quoteToggle.disabled).toBe(true);
      expect(directToggle.disabled).toBe(true);
    });

    await waitFor(() => {
      expect(quoteToggle.disabled).toBe(false);
      expect(quoteToggle.getAttribute("aria-checked")).toBe("true");
      expect(screen.getByTestId("feature-status-sessions.conversationQuote").textContent).toContain(
        "Available",
      );
    });

    fireEvent.click(directToggle);
    await waitFor(() => {
      expect(directToggle.getAttribute("aria-checked")).toBe("true");
      expect(screen.getByTestId("feature-status-lsp.directDownload").textContent).toContain(
        "Source: settings",
      );
    });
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

  it("invalidates snapshot, feature-status, and lsp-status queries on settings.updated realtime frame", async () => {
    const { MockWebSocket, sockets } = createMockWebSocketClass();
    const snapshot = await createMockClient().getSnapshot();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(snapshotKey, snapshot);
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    vi.stubGlobal("WebSocket", MockWebSocket);
    stubSnapshotFetch(vi.fn<typeof fetch>().mockResolvedValue(Response.json(snapshot)));
    const stop = startRealtime(createHttpClient("http://localhost"), queryClient);
    try {
      await waitFor(() => expect(sockets.length).toBeGreaterThan(0));
      const ws = sockets[0];
      if (!ws) throw new Error("Expected active WebSocket");
      ws.open();
      ws.receive({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 1,
            ts: new Date().toISOString(),
            sessionId: null,
            type: "settings.updated",
            payload: { settings: snapshot.settings },
          },
        ],
      });
      await waitFor(() => {
        expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
        expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["settings", "feature-status"] });
        expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["lsp-status"] });
      });
    } finally {
      stop();
    }
  });

  it("parses getFeatureStatus and discoverDeviceQueries via HTTP client schemas", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/settings/feature-status") && (init?.method ?? "GET") === "GET") {
        return new Response(
          JSON.stringify({
            schema: 1,
            lspDirectDownload: {
              requested: true,
              effective: false,
              source: "settings",
              reason: "lsp_off",
            },
            claudeForceLivePreflight: {
              requested: false,
              effective: false,
              source: "default",
              reason: null,
            },
            claudeSubscriptionVerificationRequired: true,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/api/personal-connections/device/discovery") && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            schema: 1,
            deviceId: "dev-1",
            online: true,
            supportedKinds: ["calendar_busy", "contact_selected"],
            allowedKinds: ["calendar_busy"],
            availableKinds: ["calendar_busy"],
            presenceExpiresInMs: 42000,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("not found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    const http = createHttpClient("http://127.0.0.1:4318");
    const status = await http.getFeatureStatus();
    expect(status.lspDirectDownload.requested).toBe(true);
    expect(status.lspDirectDownload.source).toBe("settings");
    expect(status.claudeSubscriptionVerificationRequired).toBe(true);

    const discovery = await http.network.discoverDeviceQueries({
      deviceId: "dev-1",
      botId: "bot-1",
      conversationId: "conv-1",
    });
    expect(discovery.online).toBe(true);
    expect(discovery.availableKinds).toEqual(["calendar_busy"]);
  });

  it("wires DeviceQuerySupport read-only discovery with capability gating and scope-change discard", async () => {
    const base = makeClient({
      capabilities: {
        "personal_assist.device_query": { state: "available" },
      },
    });
    const discoverDeviceQueries = vi.fn(async () => ({
      schema: 1 as const,
      deviceId: "dev-std-1",
      online: true,
      supportedKinds: ["calendar_busy" as const, "contact_selected" as const],
      allowedKinds: ["calendar_busy" as const],
      availableKinds: ["calendar_busy" as const],
      presenceExpiresInMs: 30000,
    }));
    const client = { ...base, network: { ...base.network, discoverDeviceQueries } };
    const status: NetworkStatus = {
      enabled: true,
      passwordSet: true,
      passwordSetAt: "2026-12-22T00:00:00.000Z",
      listening: "loopback",
      port: 4318,
      addresses: [],
      candidates: [],
      remote: false,
      devices: [
        {
          id: "dev-std-1",
          label: "Owner Phone",
          address: null,
          platform: "ios",
          scope: "mobile:standard",
          createdAt: "2026-12-22T00:00:00.000Z",
          lastSeenAt: "2026-12-22T00:00:00.000Z",
          expiresAt: "2026-12-23T00:00:00.000Z",
          current: false,
        },
      ],
    };

    renderWithClient(<DeviceQuerySupport status={status} />, client);

    const botInput = await screen.findByTestId("device-discovery-bot-id");
    const convInput = screen.getByTestId("device-discovery-conversation-id");
    const checkBtn = screen.getByTestId("device-discovery-check") as HTMLButtonElement;
    expect(checkBtn.disabled).toBe(true);

    fireEvent.change(botInput, { target: { value: "bot-1" } });
    fireEvent.change(convInput, { target: { value: "conv-1" } });
    expect(checkBtn.disabled).toBe(false);
    expect(discoverDeviceQueries).not.toHaveBeenCalled();

    fireEvent.click(checkBtn);
    await waitFor(() => {
      expect(screen.getByTestId("device-discovery-available").textContent).toBe("calendar_busy");
      expect(screen.getByTestId("device-discovery-supported").textContent).toBe(
        "calendar_busy, contact_selected",
      );
    });

    fireEvent.change(convInput, { target: { value: "conv-2" } });
    expect(screen.queryByTestId("device-discovery-result")).toBeNull();
  });

  it("hides DeviceQuerySupport when personal_assist.device_query is unavailable and clears loading on mid-request scope change", async () => {
    const status: NetworkStatus = {
      enabled: true,
      passwordSet: true,
      passwordSetAt: "2026-12-22T00:00:00.000Z",
      listening: "loopback",
      port: 4318,
      addresses: [],
      candidates: [],
      remote: false,
      devices: [
        {
          id: "dev-std-1",
          label: "Owner Phone",
          address: null,
          platform: "ios",
          scope: "mobile:standard",
          createdAt: "2026-12-22T00:00:00.000Z",
          lastSeenAt: "2026-12-22T00:00:00.000Z",
          expiresAt: "2026-12-23T00:00:00.000Z",
          current: false,
        },
      ],
    };

    const disabledClient = makeClient({
      capabilities: {
        "personal_assist.device_query": { state: "unavailable", reason: "disabled" },
      },
    });
    const hiddenView = renderWithClient(<DeviceQuerySupport status={status} />, disabledClient);
    await waitFor(() => {
      expect(disabledClient.getSnapshot).toHaveBeenCalled();
    });
    expect(screen.queryByTestId("settings-device-query-support")).toBeNull();
    hiddenView.unmount();

    let resolveFirst: ((value: unknown) => void) | null = null;
    const firstPromise = new Promise((resolve) => {
      resolveFirst = resolve;
    });
    const discoverDeviceQueries = vi
      .fn()
      .mockImplementationOnce(() => firstPromise)
      .mockResolvedValueOnce({
        schema: 1 as const,
        deviceId: "dev-std-1",
        online: true,
        supportedKinds: ["contact_selected" as const],
        allowedKinds: ["contact_selected" as const],
        availableKinds: ["contact_selected" as const],
        presenceExpiresInMs: 15000,
      });
    const enabledBase = makeClient({
      capabilities: {
        "personal_assist.device_query": { state: "available" },
      },
    });
    const enabledClient = {
      ...enabledBase,
      network: { ...enabledBase.network, discoverDeviceQueries },
    };

    renderWithClient(<DeviceQuerySupport status={status} />, enabledClient);
    const botInput = await screen.findByTestId("device-discovery-bot-id");
    const convInput = screen.getByTestId("device-discovery-conversation-id");
    const checkBtn = screen.getByTestId("device-discovery-check") as HTMLButtonElement;

    fireEvent.change(botInput, { target: { value: "bot-1" } });
    fireEvent.change(convInput, { target: { value: "conv-1" } });
    fireEvent.click(checkBtn);
    await waitFor(() => expect(checkBtn.disabled).toBe(true));

    fireEvent.change(convInput, { target: { value: "conv-2" } });
    expect(checkBtn.disabled).toBe(false);

    await act(async () => {
      resolveFirst?.({
        schema: 1,
        deviceId: "dev-std-1",
        online: true,
        supportedKinds: ["calendar_busy"],
        allowedKinds: ["calendar_busy"],
        availableKinds: ["calendar_busy"],
        presenceExpiresInMs: 30000,
      });
    });
    expect(screen.queryByTestId("device-discovery-result")).toBeNull();

    fireEvent.click(checkBtn);
    await waitFor(() => {
      expect(screen.getByTestId("device-discovery-available").textContent).toBe("contact_selected");
    });
  });

  it("fails closed on older server LSP responses, hides raw unsupported_platform code, and renders LspInstallCard strictly by installMode", () => {
    const legacy = resolveLspServerAvailability(
      makeServer({
        installed: false,
        directInstallSupported: true,
      }),
      { enabled: true, policyDisabled: false },
    );
    expect(legacy.directDownloadEnabled).toBe(false);
    expect(legacy.installMode).toBe("manual");
    expect(legacy.queryAvailable).toBe(false);

    const { rerender } = renderWithClient(
      <LspInstallCard
        server={makeServer({
          platformSupported: false,
          queryAvailable: false,
          directDownloadEnabled: false,
          installMode: "unsupported",
          unavailableCode: "unsupported_platform",
          compatibility: "unsupported_platform",
          compatibilityReason: "unsupported_platform:sourcekit_macos_only",
        })}
        worktreeRoot="/repo"
        checking={false}
        onRecheck={vi.fn()}
        onLater={vi.fn()}
        onContinueWithout={vi.fn()}
      />,
      createMockClient(),
    );

    const unsupportedCard = screen.getByTestId("lsp-install-card");
    expect(unsupportedCard.getAttribute("data-install-mode")).toBe("unsupported");
    expect(unsupportedCard.textContent).not.toContain("unsupported_platform:sourcekit_macos_only");
    expect(within(unsupportedCard).getByTestId("lsp-unsupported-notice")).toBeTruthy();
    expect(within(unsupportedCard).queryByLabelText("설치 명령 복사")).toBeNull();
    expect(within(unsupportedCard).queryByRole("button", { name: "다시 확인" })).toBeNull();

    rerender(
      <LspInstallCard
        server={makeServer({
          platformSupported: true,
          queryAvailable: false,
          directDownloadEnabled: false,
          installMode: "disabled",
          unavailableCode: "class_b_off",
        })}
        worktreeRoot="/repo"
        checking={false}
        onRecheck={vi.fn()}
        onLater={vi.fn()}
        onContinueWithout={vi.fn()}
      />,
    );
    const disabledCard = screen.getByTestId("lsp-install-card");
    expect(disabledCard.getAttribute("data-install-mode")).toBe("disabled");
    expect(disabledCard.textContent).toContain("전역 안전 스위치");
    expect(within(disabledCard).getByTestId("lsp-disabled-notice")).toBeTruthy();
    expect(within(disabledCard).queryByLabelText("설치 명령 복사")).toBeNull();

    rerender(
      <LspInstallCard
        server={makeServer({
          platformSupported: true,
          queryAvailable: false,
          directDownloadEnabled: false,
          installMode: "manual",
          unavailableCode: "network_download_not_configured",
        })}
        worktreeRoot="/repo"
        checking={false}
        onRecheck={vi.fn()}
        onLater={vi.fn()}
        onContinueWithout={vi.fn()}
      />,
    );
    const manualCard = screen.getByTestId("lsp-install-card");
    expect(manualCard.getAttribute("data-install-mode")).toBe("manual");
    expect(within(manualCard).getByLabelText("설치 명령 복사")).toBeTruthy();
    expect(within(manualCard).queryByTestId("lsp-direct-install-section")).toBeNull();

    rerender(
      <LspInstallCard
        server={makeServer({
          platformSupported: true,
          queryAvailable: false,
          directDownloadEnabled: true,
          directInstallSupported: true,
          installMode: "direct",
          unavailableCode: "not_installed",
        })}
        worktreeRoot="/repo"
        checking={false}
        onRecheck={vi.fn()}
        onLater={vi.fn()}
        onContinueWithout={vi.fn()}
      />,
    );
    const directCard = screen.getByTestId("lsp-install-card");
    expect(directCard.getAttribute("data-install-mode")).toBe("direct");
    expect(within(directCard).getByTestId("lsp-direct-install-section")).toBeTruthy();
  });

  it("blocks CodeIntelPanel queries for SourceKit on unsupported hosts", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/lsp/status")) {
          return new Response(
            JSON.stringify({
              enabled: true,
              disabledReason: null,
              policyDisabled: false,
              activeInstances: 0,
              servers: [
                makeServer({
                  language: "swift",
                  serverName: "sourcekit-lsp",
                  installed: false,
                  compatibility: "unsupported_platform",
                  compatibilityReason: "unsupported_platform:sourcekit_macos_only",
                  platformSupported: false,
                  queryAvailable: false,
                  directDownloadEnabled: false,
                  installMode: "unsupported",
                  unavailableCode: "unsupported_platform",
                }),
              ],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }
        return new Response("not found", { status: 404 });
      }),
    );

    const client = makeClient({
      capabilities: {
        "lsp.manager": { state: "available" },
      },
    });

    renderWithClient(
      <CodeIntelPanel
        sessionId="s-swift"
        worktreeRoot="/repo"
        path="Sources/App.swift"
        content="let x = 1\n"
        contentState="ready"
        onNavigate={vi.fn()}
      />,
      client,
    );

    fireEvent.click(screen.getByRole("button", { name: "코드 분석" }));
    const card = await screen.findByTestId("lsp-install-card");
    expect(card.getAttribute("data-install-mode")).toBe("unsupported");
    expect(card.textContent).not.toContain("unsupported_platform:sourcekit_macos_only");
    expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
    expect(within(card).queryByLabelText("설치 명령 복사")).toBeNull();
  });
});
