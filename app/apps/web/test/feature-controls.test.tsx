import type {
  CapabilityState,
  FeatureStatusResponse,
  LspServerDiscovery,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodeIntelPanel } from "@/components/lsp/code-intel-panel";
import { LspInstallCard } from "@/components/lsp/install-card";
import { resolveLspServerAvailability } from "@/components/lsp/lsp-api";
import {
  GeneralFeatureControls,
  ProviderFeatureControls,
} from "@/components/settings/feature-controls";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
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
    updateSettingsError?: Error;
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
  return {
    ...base,
    getSnapshot: async () => {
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
    },
    getFeatureStatus: vi.fn(async () => currentFeatureStatus),
    updateSettings: vi.fn(async (patch) => {
      if (opts.updateSettingsError) {
        throw opts.updateSettingsError;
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
    }),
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

  it("renders all 9 opt-in controls, distinguishes configured preference from effective availability, and disables lsp.bridgeEnabled when lsp.manager is unavailable", async () => {
    const client = makeClient({
      capabilities: {
        "lsp.manager": { state: "unavailable", reason: "disabled" },
        "lsp.bridge": { state: "unavailable", reason: "disabled" },
        "sessions.conversation_quote": { state: "unavailable", reason: "disabled" },
        "sessions.approved_recall": { state: "unavailable", reason: "disabled" },
        "bots.memory_restore_review": { state: "unavailable", reason: "disabled" },
        "providers.multi_account_login": { state: "unavailable", reason: "disabled" },
        "providers.agy_read_only": { state: "unavailable", reason: "disabled" },
      },
      featureStatus: {
        schema: 1,
        lspDirectDownload: {
          requested: false,
          effective: false,
          source: "environment",
          reason: "lsp_off",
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
      expect(
        screen.getByTestId("feature-status-providers.agyReadOnlySandbox").textContent,
      ).toContain("Enabled in settings");
      expect(
        screen.getByTestId("feature-status-providers.agyReadOnlySandbox").textContent,
      ).toContain("Unavailable");
      expect(screen.getByTestId("feature-status-lsp.directDownload").textContent).toContain(
        "Source: environment",
      );
      expect(
        screen.getByTestId("feature-extra-providers.claudeForceLivePreflight").textContent,
      ).toContain("Mandatory account verification active");
    });
  });

  it("refreshes snapshot capabilities and feature-status after toggling and rolls back on error", async () => {
    const client = makeClient({
      capabilities: {
        "sessions.conversation_quote": { state: "unavailable", reason: "disabled" },
      },
    });

    renderWithClient(<GeneralFeatureControls />, client);

    const quoteToggle = (await screen.findByTestId(
      "feature-toggle-sessions.conversationQuote",
    )) as HTMLButtonElement;
    await waitFor(() => {
      expect(screen.getByTestId("feature-status-sessions.conversationQuote").textContent).toContain(
        "Unavailable",
      );
      expect(screen.getByTestId("feature-status-lsp.directDownload").textContent).toContain(
        "Source: default",
      );
    });
    expect(quoteToggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(quoteToggle);
    await waitFor(() => {
      expect(quoteToggle.getAttribute("aria-checked")).toBe("true");
      expect(screen.getByTestId("feature-status-sessions.conversationQuote").textContent).toContain(
        "Available",
      );
    });

    const directToggle = screen.getByTestId(
      "feature-toggle-lsp.directDownload",
    ) as HTMLButtonElement;
    fireEvent.click(directToggle);
    await waitFor(() => {
      expect(directToggle.getAttribute("aria-checked")).toBe("true");
      expect(screen.getByTestId("feature-status-lsp.directDownload").textContent).toContain(
        "Source: settings",
      );
    });
  });

  it("preserves last confirmed value when PATCH /api/settings fails", async () => {
    const client = makeClient({
      capabilities: {
        "sessions.approved_recall": { state: "unavailable", reason: "disabled" },
      },
      updateSettingsError: new Error("release_prerequisite_unmet"),
    });

    renderWithClient(<GeneralFeatureControls />, client);

    const recallToggle = (await screen.findByTestId(
      "feature-toggle-sessions.approvedRecall",
    )) as HTMLButtonElement;
    expect(recallToggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(recallToggle);
    await waitFor(() => {
      expect(client.updateSettings).toHaveBeenCalledTimes(1);
      expect(recallToggle.getAttribute("aria-checked")).toBe("false");
    });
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

    const discovery = await http.discoverDeviceQueries({
      deviceId: "dev-1",
      botId: "bot-1",
      conversationId: "conv-1",
    });
    expect(discovery.online).toBe(true);
    expect(discovery.availableKinds).toEqual(["calendar_busy"]);
  });

  it("fails closed on older server LSP responses and renders LspInstallCard strictly by installMode", () => {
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
    expect(within(unsupportedCard).getByTestId("lsp-unsupported-notice")).toBeTruthy();
    expect(within(unsupportedCard).queryByLabelText("설치 명령 복사")).toBeNull();
    expect(within(unsupportedCard).queryByTestId("lsp-direct-install-action")).toBeNull();
    expect(within(unsupportedCard).queryByRole("button", { name: "다시 확인" })).toBeNull();

    rerender(
      <LspInstallCard
        server={makeServer({
          platformSupported: true,
          queryAvailable: false,
          directDownloadEnabled: false,
          installMode: "disabled",
          unavailableCode: "lsp_off",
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
    expect(within(manualCard).queryByTestId("lsp-direct-install-action")).toBeNull();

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
        onRequestDirectInstall={vi.fn()}
      />,
    );
    const directCard = screen.getByTestId("lsp-install-card");
    expect(directCard.getAttribute("data-install-mode")).toBe("direct");
    expect(within(directCard).getByTestId("lsp-direct-install-action")).toBeTruthy();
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
    expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
    expect(within(card).queryByLabelText("설치 명령 복사")).toBeNull();
  });
});
