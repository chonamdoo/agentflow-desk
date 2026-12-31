import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { McpCatalogEntry, McpMarketplaceInstallView } from "@codeden/contracts";
import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ConnectWizardModal } from "@/components/channels/connect-wizard-modal";
import { ConnectionsHub } from "@/components/connections/connections-hub";
import type { ExternalBotEntry } from "@/components/connections/connections-model";
import { ExternalBotsTab } from "@/components/connections/external-bots-tab";
import { McpInstallDrawer } from "@/components/mcp-marketplace/McpInstallDrawer";
import { resolveAboutVersions } from "@/components/settings/about-model";
import { AboutSettings } from "@/components/settings/about-settings";
import { NetworkSettings } from "@/components/settings/sections-network";
import { AppShell } from "@/components/shell/app-shell";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { platform } from "@/lib/platform";
import { setSnapshotHost } from "@/lib/snapshot-inbox";
import { ChannelsPage } from "@/routes/channels";
import { SettingsPage } from "@/routes/settings";
import { SetupPage } from "@/routes/setup";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const SAMPLE_ENTRY: McpCatalogEntry = {
  id: "github",
  name: "github",
  titleKo: "GitHub",
  summaryKo: "저장소와 이슈, PR 조회",
  publisher: "GitHub",
  trustTier: "verified_official",
  category: "dev_code",
  transport: "streamable-http",
  hostCompat: "both",
  riskTier: "mutating_requires_approval",
  defaultActionClasses: ["read_remote_verified", "write_external"],
  urlTemplate: "https://api.githubcopilot.com/mcp/",
  requiredSecrets: [],
  configFields: [],
  expectedToolsPreview: ["get_issue"],
  tags: ["git"],
};

const SAMPLE_INSTALL: McpMarketplaceInstallView = {
  installId: "github",
  catalogId: "github",
  name: "github",
  titleKo: "GitHub",
  publisher: "GitHub",
  trustTier: "verified_official",
  category: "dev_code",
  transport: "streamable-http",
  riskTier: "mutating_requires_approval",
  pinnedVersion: "1.0.0",
  enabled: true,
  specWithoutSecrets: { type: "http", url: "https://api.githubcopilot.com/mcp/" },
  vaultRefs: {},
  targetProviders: ["claude"],
  targetBotIds: [],
  toolManifestSha256: null,
  lastTestOk: true,
  lastTestError: null,
  lastToolCount: 3,
  discoveredTools: [{ name: "get_issue", description: "Read issue" }],
  installedAt: 1000,
  updatedAt: 1000,
};

function mockDesktopViewport(width = 1280) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        matches:
          (query.includes("767.98px") && width < 768) ||
          (query.includes("1023.98px") && width < 1024) ||
          (query.includes("1279.98px") && width < 1280),
        media: query,
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as unknown as MediaQueryList,
  );
}

const DEFAULT_CAPABILITIES_RESPONSE = {
  channels: [
    {
      id: "gmail",
      canReceive: true,
      canDraft: true,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "imap",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: false,
      supportsSmtp: false,
      readOnlyMode: true,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "telegram",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: true,
    },
    {
      id: "slack",
      canReceive: true,
      canDraft: true,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "discord",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "whatsapp",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "x",
      canReceive: false,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "linkedin",
      canReceive: false,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "threads",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "webhook",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: false,
      supportsSmtp: false,
      readOnlyMode: true,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "personal_mail",
      canReceive: true,
      canDraft: true,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
    {
      id: "personal_calendar",
      canReceive: true,
      canDraft: false,
      canSendAfterApproval: true,
      supportsSmtp: false,
      readOnlyMode: false,
      requiresDesktopSetup: true,
      supportsAutoIngest: false,
    },
  ],
  mcp: {
    scopeModes: ["all_allowed_bots", "selected_bots_only"],
    desktopOnlyInstall: true,
  },
  externalBots: {
    pairingSupported: false,
    optInDefaultOff: true,
    fixedSecurityLocks: ["read_only", "no_tools", "no_host_access"],
    oneClickRevoke: true,
    catalog: [
      { id: "muse_ai", status: "planned" },
      { id: "pickle", status: "planned" },
    ],
  },
};

function stubConnectorFetch() {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.includes("/api/connections/capabilities")) {
        return new Response(JSON.stringify(DEFAULT_CAPABILITIES_RESPONSE), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.includes("/api/external-bots")) {
        return new Response(JSON.stringify({ bots: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.includes("/api/connectors")) {
        return new Response(
          JSON.stringify({
            connectors: [
              {
                id: "gmail-primary",
                kind: "gmail",
                label: "업무 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:1111",
                accountLabel: "kim@studio.kr",
                scopes: [
                  "https://www.googleapis.com/auth/gmail.readonly",
                  "https://www.googleapis.com/auth/gmail.send",
                ],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 1,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "imap-primary",
                kind: "imap_smtp",
                label: "회사 메일",
                transportMode: "imap_smtp",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:2222",
                accountLabel: "work@company.kr",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "slack-primary",
                kind: "slack",
                label: "Slack",
                transportMode: "socket",
                state: "error",
                hasCredentials: true,
                credentialFingerprint: "sha256:3333",
                accountLabel: "studio-team",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 2,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: "token_expired",
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "threads-primary",
                kind: "threads",
                label: "Threads",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:4444",
                accountLabel: "@studio_kr",
                scopes: ["threads_basic", "threads_content_publish"],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
            ],
            mcpConnectors: [],
            oauthConfiguredProviders: ["gmail"],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      if (url.includes("/api/channels/connectors")) {
        return new Response(JSON.stringify({ connectors: [], recentEvents: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response(JSON.stringify({}), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }),
  );
}

function makeClient() {
  const base = createMockClient();
  return {
    ...base,
    mcpMarketplace: {
      ...base.mcpMarketplace,
      catalog: vi.fn(async () => ({
        entries: [SAMPLE_ENTRY],
        source: "builtin" as const,
        currentHostKind: "local_mac" as const,
        remoteUpdatedAt: null,
      })),
      installs: vi.fn(async () => ({ installs: [SAMPLE_INSTALL] })),
    },
  };
}

describe("Dedicated Settings left sidebar and unified 3-tab Connections screen", () => {
  beforeEach(() => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setNavOpen(false);
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("switches desktop left sidebar to dedicated Settings nav on /settings/connections and exits back to workspace", async () => {
    mockDesktopViewport(1280);
    stubConnectorFetch();
    const client = makeClient();
    await client.updateSettings({ appearance: { language: "ko" } });

    const root = createRootRoute({ component: AppShell });
    const inboxRoute = createRoute({
      getParentRoute: () => root,
      path: "/inbox",
      component: () => <div data-testid="workspace-surface">Workspace</div>,
    });
    const settingsRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings/$section",
      component: function SettingsRoute() {
        const { section } = settingsRoute.useParams();
        return <SettingsPage section={section} />;
      },
    });
    const router = createRouter({
      routeTree: root.addChildren([inboxRoute, settingsRoute]),
      history: createMemoryHistory({
        initialEntries: ["/inbox", "/settings/connections"],
        initialIndex: 1,
      }),
    });

    const view = render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const shell = await screen.findByTestId("settings-shell");
    const rail = await screen.findByTestId("settings-rail");
    expect(shell.getAttribute("role")).toBe("dialog");
    expect(shell.getAttribute("data-mode")).toBe("overlay");
    expect(rail.tagName).toBe("NAV");
    expect(view.container.querySelectorAll('[data-testid="app-sidebar"]')).toHaveLength(1);
    expect(screen.getByTestId("app-sidebar").closest("[inert]")).not.toBeNull();
    expect(screen.getByTestId("settings-exit-btn").getAttribute("aria-label")).toBe("설정 닫기");
    expect(within(rail).getByTestId("settings-search-input").getAttribute("placeholder")).toBe(
      "설정 검색",
    );
    expect(within(rail).getByTestId("settings-nav-connections").getAttribute("aria-current")).toBe(
      "page",
    );
    expect(await screen.findByTestId("connections-hub")).toBeTruthy();

    fireEvent.click(screen.getByTestId("settings-exit-btn"));
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
    expect(screen.getByTestId("app-sidebar").closest("[inert]")).toBeNull();
  });

  it("renders all 3 tabs, honest MCP scope copy, Gmail approval lock, IMAP read-only without send button, Threads post-after-approval, and reconnect notice", async () => {
    stubConnectorFetch();
    const client = makeClient();
    renderWithClient(<ConnectionsHub initialTab="mcp" />, client);

    expect(screen.getByTestId("connections-tab-mcp").textContent).toContain("도구 MCP");
    expect(screen.getByTestId("connections-tab-channels").textContent).toContain(
      "메신저·이메일 채널",
    );
    expect(screen.getByTestId("connections-tab-external-bots").textContent).toContain(
      "외부 봇 연결",
    );

    expect(await screen.findByTestId("connections-mcp-scope-all")).toBeTruthy();
    expect(screen.getByTestId("connections-mcp-scope-all").textContent).toContain("모든 허용된 봇");
    expect(screen.getByTestId("connections-mcp-scope-selected").textContent).toContain(
      "선택한 봇만",
    );

    fireEvent.click(screen.getByTestId("connections-tab-channels"));
    expect(await screen.findByTestId("channels-action-needed-section")).toBeTruthy();
    expect(screen.getByTestId("channel-reconnect-notice").textContent).toContain(
      "기존 봇·방 연결은 그대로 유지돼요",
    );

    fireEvent.click(screen.getByTestId("connections-channel-row-gmail-primary"));
    const gmailPanel = screen.getByTestId("connections-channel-detail-panel");
    expect(gmailPanel.textContent).toContain("읽기 · 검색 · 초안 · 승인 후 답장 발송");
    expect(
      within(gmailPanel).getByTestId("gmail-approval-locked-switch").getAttribute("aria-checked"),
    ).toBe("true");
    const gmailCheckBtn = within(gmailPanel).getByTestId("connections-channel-check-btn");
    expect(gmailCheckBtn.textContent).toBe("연결 확인");
    expect(gmailPanel.textContent).not.toContain("테스트 발송");

    fireEvent.click(screen.getByTestId("connections-channel-row-imap-primary"));
    const imapPanel = screen.getByTestId("connections-channel-detail-panel");
    expect(imapPanel.textContent).toContain("SMTP 발송 미지원");
    expect(within(imapPanel).queryByTestId("connections-channel-send-test-btn")).toBeNull();

    fireEvent.click(screen.getByTestId("connections-channel-row-threads-primary"));
    const threadsPanel = screen.getByTestId("connections-channel-detail-panel");
    expect(screen.queryByTestId("threads-draft-only-notice")).toBeNull();
    expect(threadsPanel.textContent).toContain("승인 후 게시");
  });

  it("shows natural Korean external bot status copy without dev jargon", async () => {
    stubConnectorFetch();
    const client = makeClient();
    const pairedBots: ExternalBotEntry[] = [
      {
        botId: "muse-1",
        displayName: "뮤즈봇",
        providerLabel: "뮤즈 스튜디오",
        summary: "글쓰기와 자료 정리",
        status: "limit_reached",
        lastActiveLabel: "오늘 09:12",
        rooms: [{ roomId: "r1", name: "나와의 1:1 대화", kind: "direct", active: true }],
      },
      {
        botId: "tr-1",
        displayName: "번역 봇",
        providerLabel: "외부 번역",
        summary: "다국어 번역",
        status: "subscription_paused",
        lastActiveLabel: null,
        rooms: [],
      },
      {
        botId: "sum-1",
        displayName: "요약 봇",
        providerLabel: "외부 요약",
        summary: "회의 내용 정리",
        status: "auth_expired",
        lastActiveLabel: null,
        rooms: [],
      },
    ];

    renderWithClient(
      <ConnectionsHub
        initialTab="external-bots"
        pairedExternalBots={pairedBots}
        onDisconnectExternalBot={vi.fn()}
      />,
      client,
    );

    const panel = await screen.findByTestId("connections-external-bots-panel");
    expect(panel.textContent).toContain("읽기 전용 · 도구 실행 꺼짐");
    expect(panel.textContent).toContain("사용 한도에 닿아 잠시 멈췄어요");
    expect(panel.textContent).toContain("구독 중지");
    expect(panel.textContent).toContain("다시 로그인 필요");
    expect(panel.textContent).toContain("연결 끊기");
    expect(panel.textContent).not.toContain("쿨다운");
    expect(panel.textContent).not.toContain("바인딩");
    expect(panel.textContent).not.toContain("executed=false");
  });

  it("shows muse.ai and Pickle catalog entries when no external bots are paired yet", async () => {
    stubConnectorFetch();
    const client = makeClient();
    renderWithClient(<ConnectionsHub initialTab="external-bots" />, client);

    const panel = await screen.findByTestId("connections-external-bots-panel");
    expect(await screen.findByTestId("external-bots-empty")).toBeTruthy();
    expect(panel.textContent).toContain("뮤즈봇 (muse.ai)");
    expect(panel.textContent).toContain("피클 (Pickle)");
  });

  it("shows honest bot scope radio choice inside McpInstallDrawer and blocks saving with 0 selected bots", () => {
    renderWithClient(
      <McpInstallDrawer
        entry={SAMPLE_ENTRY}
        bots={[{ botId: "bot-1", name: "리서치 봇" }]}
        onClose={vi.fn()}
        onInstalled={vi.fn()}
      />,
    );

    const allRadio = screen.getByTestId("mcp-bot-scope-all");
    const selectedRadio = screen.getByTestId("mcp-bot-scope-selected");
    const previewBtn = screen.getByTestId("mcp-install-preview-btn") as HTMLButtonElement;
    expect(allRadio.getAttribute("aria-checked")).toBe("true");
    expect(allRadio.textContent).toContain("모든 허용된 봇");
    expect(selectedRadio.textContent).toContain("선택한 봇만");
    expect(previewBtn.disabled).toBe(false);

    fireEvent.click(selectedRadio);
    expect(selectedRadio.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByTestId("mcp-bot-scope-error")).toBeTruthy();
    expect(previewBtn.disabled).toBe(true);

    const botBtn = screen.getByRole("button", { name: "리서치 봇" });
    fireEvent.click(botBtn);
    expect(screen.queryByTestId("mcp-bot-scope-error")).toBeNull();
    expect(previewBtn.disabled).toBe(false);
  });

  it("closes MCP and channel detail panels cleanly, supports multiple accounts per kind, and handles fail-closed gate & disconnect failure honestly", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return new Response(JSON.stringify(DEFAULT_CAPABILITIES_RESPONSE), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/connectors/") && init?.method === "DELETE") {
          return new Response(JSON.stringify({ ok: false }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/connectors")) {
          return new Response(
            JSON.stringify({
              connectors: [
                {
                  id: "gmail-work",
                  kind: "gmail",
                  label: "회사 메일",
                  transportMode: "oauth_polling",
                  state: "connected",
                  hasCredentials: true,
                  credentialFingerprint: "sha256:1",
                  accountLabel: "work@studio.kr",
                  scopes: [],
                  allowlist: {
                    allowlistedSenders: ["a@studio.kr"],
                    allowlistedChannels: ["chan-keep"],
                    ownerOnlyChat: true,
                  },
                  boundBotCount: 1,
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: null,
                  updatedAt: "2026-12-29T00:00:00.000Z",
                },
                {
                  id: "gmail-personal",
                  kind: "gmail",
                  label: "개인 메일",
                  transportMode: "oauth_polling",
                  state: "connected",
                  hasCredentials: true,
                  credentialFingerprint: "sha256:2",
                  accountLabel: "me@studio.kr",
                  scopes: [],
                  allowlist: {
                    allowlistedSenders: [],
                    allowlistedChannels: [],
                    ownerOnlyChat: true,
                  },
                  boundBotCount: 0,
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: null,
                  updatedAt: "2026-12-29T00:00:00.000Z",
                },
              ],
              mcpConnectors: [],
              oauthConfiguredProviders: ["gmail"],
              gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/channels/connectors")) {
          return new Response(
            JSON.stringify({
              connectors: [
                {
                  provider: "discord",
                  connectorId: "discord",
                  configured: true,
                  enabled: true,
                  mode: "webhook",
                  webhookPath: "/api/channels/connectors/discord/webhook",
                  signatureAlgorithm: "Ed25519",
                  signatureHeader: "x-signature-ed25519",
                  signatureVerified: true,
                  hasCredentials: true,
                  credentialFingerprint: "sha256:dc",
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: null,
                  pollingActive: false,
                },
              ],
              recentEvents: [
                {
                  id: "evt_1",
                  provider: "discord",
                  direction: "inbound",
                  outcome: "ok",
                  detail: "msg",
                  at: "2026-12-29T00:00:00.000Z",
                },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/channels/ingress")) {
          return new Response(
            JSON.stringify({
              webhookIngress: {
                configured: false,
                endpointBasePath: "/api/webhooks",
                supportedProviders: [],
                configuredProviders: [],
                signatureHeader: "x-signature",
                signatureAlgorithm: "HMAC-SHA256",
                maxBodyBytes: 65536,
                maxReplaySkewSeconds: 300,
                allowedActions: [],
              },
              inboundEmail: {
                mode: "read_only_trigger",
                previewPath: "/api/channels/inbound/email/preview",
                taint: 1,
                authorityCeiling: 1,
                maxAutonomyMode: "read_and_draft",
                approvalAllowed: false,
                outboundSendAllowed: false,
                maxBodyBytes: 65536,
                allowedActions: [],
                rejectedCommandClasses: [],
              },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response(JSON.stringify({}), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }),
    );

    const client = makeClient();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrap = (node: React.ReactNode) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>{node}</TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );
    const { rerender } = render(
      wrap(<ConnectionsHub activeTab="mcp" bots={[{ botId: "b1", name: "리서치 봇" }]} />),
    );

    const mcpPanel = await screen.findByTestId("connections-mcp-detail-panel");
    fireEvent.click(within(mcpPanel).getByRole("button", { name: "상세 닫기" }));
    expect(screen.queryByTestId("connections-mcp-detail-panel")).toBeNull();

    rerender(
      wrap(<ConnectionsHub activeTab="channels" bots={[{ botId: "b1", name: "리서치 봇" }]} />),
    );
    expect(await screen.findByTestId("connections-channel-row-gmail-work")).toBeTruthy();
    expect(screen.getByTestId("connections-channel-row-gmail-personal")).toBeTruthy();

    fireEvent.click(screen.getByTestId("connections-channel-row-signed_webhook"));
    expect(screen.getByTestId("connections-channel-detail-panel").textContent).toContain("미연결");

    fireEvent.click(screen.getByTestId("connections-channel-row-discord"));
    expect(screen.getByTestId("connections-channel-manage-btn")).toBeTruthy();
    expect(screen.queryByTestId("connections-channel-connect-btn")).toBeNull();

    fireEvent.click(screen.getByTestId("connections-channel-row-gmail-work"));
    fireEvent.click(screen.getByTestId("connections-channel-disconnect-btn"));
    fireEvent.click(screen.getByTestId("connections-channel-disconnect-confirm"));
    expect(await screen.findByTestId("connections-error")).toBeTruthy();
    expect(screen.queryByTestId("connections-notice")).toBeNull();

    const chPanel = screen.getByTestId("connections-channel-detail-panel");
    fireEvent.click(within(chPanel).getByRole("button", { name: "상세 닫기" }));
    expect(screen.queryByTestId("connections-channel-detail-panel")).toBeNull();
  });

  it("blocks mutations fail-closed when gate fetch fails and hides send-allow on IMAP", async () => {
    const startOAuthSpy = vi.fn(async () => ({
      state: "st-threads",
      authorizeUrl: "https://threads.net/oauth/authorize?state=st-threads",
      mode: "loopback",
    }));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return new Response(JSON.stringify(DEFAULT_CAPABILITIES_RESPONSE), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/oauth/start") && init?.method === "POST") {
          const res = await startOAuthSpy();
          return new Response(JSON.stringify(res), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/connectors")) {
          return new Response("down", { status: 500 });
        }
        if (url.includes("/api/channels/connectors")) {
          return new Response(JSON.stringify({ connectors: [], recentEvents: [] }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const client = makeClient();
    renderWithClient(<ConnectionsHub initialTab="channels" />, client);
    expect(await screen.findByTestId("connections-gate-error")).toBeTruthy();
    expect((screen.getByTestId("channels-open-wizard-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );

    const wizardImap = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="imap_smtp"
        gateBlocked={false}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );
    fireEvent.click(within(wizardImap.container).getByTestId("wizard-next-btn"));
    expect(within(wizardImap.container).queryByTestId("wizard-allow-send-toggle")).toBeNull();
    wizardImap.unmount();

    const wizardThreads = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="threads"
        gateBlocked={false}
        oauthConfiguredProviders={["threads"]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );
    fireEvent.click(within(wizardThreads.container).getByTestId("wizard-advanced-toggle"));
    const allowSendToggle = within(wizardThreads.container).getByTestId(
      "wizard-allow-send-toggle",
    ) as HTMLInputElement;
    expect(allowSendToggle.checked).toBe(false);
    fireEvent.click(allowSendToggle);
    expect(allowSendToggle.checked).toBe(true);
    const connectBtn = within(wizardThreads.container).getByTestId(
      "wizard-oauth-connect-btn",
    ) as HTMLButtonElement;
    fireEvent.click(connectBtn);
    const errorBanner = await within(wizardThreads.container).findByTestId("wizard-error-banner");
    expect(errorBanner.textContent).toContain("연결 가능 상태를 확인하지 못했어요");
    expect(startOAuthSpy).toHaveBeenCalledTimes(0);
    expect(connectBtn.disabled).toBe(false);
    wizardThreads.unmount();
  });

  it("starts OAuth with includeSendScope after unblocked capability refetch for Threads and Gmail, and blocks when refetch returns blocked or missing capability", async () => {
    const startOAuthCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    let refetchResponse = {
      status: 200,
      body: {
        connectors: [],
        mcpConnectors: [],
        oauthConfiguredProviders: ["threads", "gmail"],
        gate: { blocked: false, code: null, hostMode: "normal", estop: false },
      } as Record<string, unknown>,
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/oauth/start") && init?.method === "POST") {
          startOAuthCalls.push({
            url,
            body: JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>,
          });
          return new Response(
            JSON.stringify({
              state: "st-ok",
              authorizeUrl: "https://example.test/oauth/authorize?state=st-ok",
              mode: "loopback",
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/connectors")) {
          return new Response(JSON.stringify(refetchResponse.body), {
            status: refetchResponse.status,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return new Response(JSON.stringify({ connectors: [], recentEvents: [] }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const client = makeClient();
    const wizardThreads = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="threads"
        gateBlocked={false}
        oauthConfiguredProviders={["threads"]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );
    fireEvent.click(within(wizardThreads.container).getByTestId("wizard-advanced-toggle"));
    fireEvent.click(within(wizardThreads.container).getByTestId("wizard-allow-send-toggle"));
    fireEvent.click(within(wizardThreads.container).getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() => expect(startOAuthCalls).toHaveLength(1));
    expect(startOAuthCalls[0]?.body).toMatchObject({ kind: "threads", includeSendScope: true });
    wizardThreads.unmount();

    const wizardGmail = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="gmail"
        gateBlocked={false}
        oauthConfiguredProviders={["gmail"]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );
    fireEvent.click(within(wizardGmail.container).getByTestId("wizard-advanced-toggle"));
    fireEvent.click(within(wizardGmail.container).getByTestId("wizard-allow-send-toggle"));
    fireEvent.click(within(wizardGmail.container).getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() => expect(startOAuthCalls).toHaveLength(2));
    expect(startOAuthCalls[1]?.body).toMatchObject({ kind: "gmail", includeSendScope: true });

    refetchResponse = {
      status: 200,
      body: {
        connectors: [],
        mcpConnectors: [],
        oauthConfiguredProviders: ["gmail"],
        gate: { blocked: true, code: "estop_active", hostMode: "normal", estop: true },
      },
    };
    fireEvent.click(within(wizardGmail.container).getByTestId("wizard-oauth-connect-btn"));
    const blockedBanner = await within(wizardGmail.container).findByTestId("wizard-error-banner");
    expect(blockedBanner.textContent).toContain("전체 봇 멈춤");
    expect(startOAuthCalls).toHaveLength(2);

    refetchResponse = {
      status: 200,
      body: {
        connectors: [],
        mcpConnectors: [],
        oauthConfiguredProviders: [],
        gate: { blocked: false, code: null, hostMode: "normal", estop: false },
      },
    };
    fireEvent.click(within(wizardGmail.container).getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() =>
      expect(
        within(wizardGmail.container).getByTestId("wizard-error-banner").textContent,
      ).toContain("브라우저 연결 설정이 준비되지 않았어요"),
    );
    expect(startOAuthCalls).toHaveLength(2);
    wizardGmail.unmount();
  });

  it("preserves typed inputs when re-clicking the active channel kind and resets them when switching kinds", () => {
    const client = makeClient();
    const wizard = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="telegram"
        gateBlocked={false}
        oauthConfiguredProviders={[]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );
    const labelInput = within(wizard.container).getByTestId(
      "wizard-label-input",
    ) as HTMLInputElement;
    const tokenInput = within(wizard.container).getByTestId("wizard-bot-token") as HTMLInputElement;
    fireEvent.change(labelInput, { target: { value: "내 텔레그램" } });
    fireEvent.change(tokenInput, { target: { value: "12345:KEEP_ME" } });
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    const allowlistInput = within(wizard.container).getByTestId(
      "wizard-allowlist-input",
    ) as HTMLInputElement;
    fireEvent.change(allowlistInput, { target: { value: "owner-1" } });
    fireEvent.click(within(wizard.container).getByRole("button", { name: "이전" }));

    fireEvent.click(within(wizard.container).getByTestId("wizard-kind-telegram"));
    expect(
      (within(wizard.container).getByTestId("wizard-label-input") as HTMLInputElement).value,
    ).toBe("내 텔레그램");
    expect(
      (within(wizard.container).getByTestId("wizard-bot-token") as HTMLInputElement).value,
    ).toBe("12345:KEEP_ME");
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    expect(
      (within(wizard.container).getByTestId("wizard-allowlist-input") as HTMLInputElement).value,
    ).toBe("owner-1");
    fireEvent.click(within(wizard.container).getByRole("button", { name: "이전" }));

    fireEvent.click(within(wizard.container).getByTestId("wizard-kind-slack"));
    expect(
      (within(wizard.container).getByTestId("wizard-label-input") as HTMLInputElement).value,
    ).toBe("");
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    expect(
      (within(wizard.container).getByTestId("wizard-allowlist-input") as HTMLInputElement).value,
    ).toBe("");
    wizard.unmount();
  });

  it("fails closed on gate refetch error inside open disconnect confirmation and wizard save button", async () => {
    let failGate = false;
    let deleteCalled = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return new Response(JSON.stringify(DEFAULT_CAPABILITIES_RESPONSE), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/connectors/") && init?.method === "DELETE") {
          deleteCalled = true;
          return new Response(JSON.stringify({ ok: true }), { status: 200 });
        }
        if (url.includes("/api/connectors")) {
          if (failGate) return new Response("gate down", { status: 500 });
          return new Response(
            JSON.stringify({
              connectors: [
                {
                  id: "gmail-primary",
                  kind: "gmail",
                  label: "Gmail",
                  transportMode: "oauth_polling",
                  state: "connected",
                  hasCredentials: true,
                  credentialFingerprint: "sha256:1111",
                  accountLabel: "kim@studio.kr",
                  scopes: [],
                  allowlist: {
                    allowlistedSenders: [],
                    allowlistedChannels: [],
                    ownerOnlyChat: true,
                  },
                  boundBotCount: 0,
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: null,
                  updatedAt: "2026-12-29T00:00:00.000Z",
                },
              ],
              mcpConnectors: [],
              oauthConfiguredProviders: ["gmail"],
              gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/channels/connectors")) {
          return new Response(JSON.stringify({ connectors: [], recentEvents: [] }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const client = makeClient();
    renderWithClient(<ConnectionsHub initialTab="channels" />, client);
    await screen.findByTestId("connections-channel-row-gmail-primary");
    fireEvent.click(screen.getByTestId("connections-channel-disconnect-btn"));
    const confirmBtn = screen.getByTestId(
      "connections-channel-disconnect-confirm",
    ) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(false);

    failGate = true;
    fireEvent.click(screen.getByTestId("connections-refresh-btn"));
    await screen.findByTestId("connections-gate-error");
    expect(confirmBtn.disabled).toBe(true);
    fireEvent.click(confirmBtn);
    expect(deleteCalled).toBe(false);

    const wizard = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="slack"
        gateBlocked
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    fireEvent.click(within(wizard.container).getByTestId("wizard-confirm-policy-checkbox"));
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    const saveBtn = within(wizard.container).getByTestId(
      "wizard-save-test-btn",
    ) as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    wizard.unmount();
  });

  it("isolates messenger adapter errors from unrelated unified rows, prioritizes manage button on messenger-only error rows, resets wizard state on kind switch, and opens catalog under channels tab", async () => {
    let capturedUpsert: Record<string, unknown> | null = null;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return new Response(JSON.stringify(DEFAULT_CAPABILITIES_RESPONSE), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.endsWith("/api/connectors") && init?.method === "POST") {
          capturedUpsert = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
          return new Response(
            JSON.stringify({
              connector: {
                id: "telegram-primary",
                kind: "telegram",
                label: "Telegram 연결",
                transportMode: "polling",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:tg",
                accountLabel: null,
                scopes: [],
                allowlist: {
                  allowlistedSenders: [],
                  allowlistedChannels: [],
                  ownerOnlyChat: true,
                },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
            }),
            { status: 201, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.endsWith("/api/connectors/telegram-primary/test") && init?.method === "POST") {
          return new Response(JSON.stringify({ ok: true, accountLabel: "@bot" }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/connectors")) {
          return new Response(
            JSON.stringify({
              connectors: [
                {
                  id: "slack-work",
                  kind: "slack",
                  label: "업무 Slack",
                  transportMode: "socket",
                  state: "connected",
                  hasCredentials: true,
                  credentialFingerprint: "sha256:sw",
                  accountLabel: "work-team",
                  scopes: [],
                  allowlist: {
                    allowlistedSenders: ["U_OLD"],
                    allowlistedChannels: ["C_OLD"],
                    ownerOnlyChat: true,
                  },
                  boundBotCount: 1,
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: null,
                  updatedAt: "2026-12-29T00:00:00.000Z",
                },
              ],
              mcpConnectors: [],
              oauthConfiguredProviders: [],
              gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/channels/connectors")) {
          return new Response(
            JSON.stringify({
              connectors: [
                {
                  provider: "slack",
                  connectorId: "slack-legacy",
                  configured: true,
                  enabled: true,
                  mode: "webhook",
                  webhookPath: "/api/channels/connectors/slack/webhook",
                  signatureAlgorithm: "HMAC-SHA256",
                  signatureHeader: "x-slack-signature",
                  signatureVerified: true,
                  hasCredentials: true,
                  credentialFingerprint: "sha256:sl",
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: "legacy_error",
                  pollingActive: false,
                },
                {
                  provider: "discord",
                  connectorId: "discord-1",
                  configured: true,
                  enabled: true,
                  mode: "webhook",
                  webhookPath: "/api/channels/connectors/discord/webhook",
                  signatureAlgorithm: "Ed25519",
                  signatureHeader: "x-signature-ed25519",
                  signatureVerified: true,
                  hasCredentials: true,
                  credentialFingerprint: "sha256:dc",
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: "gateway_error",
                  pollingActive: false,
                },
              ],
              recentEvents: [],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const client = makeClient();
    const hub = renderWithClient(<ConnectionsHub initialTab="channels" />, client);
    const slackRow = await screen.findByTestId("connections-channel-row-slack-work");
    expect(slackRow.textContent).toContain("연결됨");
    expect(slackRow.textContent).not.toContain("다시 로그인 필요");

    fireEvent.click(screen.getByTestId("connections-channel-row-discord"));
    expect(screen.getByTestId("connections-channel-manage-btn")).toBeTruthy();
    expect(screen.queryByTestId("connections-channel-reconnect-btn")).toBeNull();
    const onConnected = vi.fn(async () => {});
    hub.unmount();

    const wizard = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="slack"
        connectorId="slack-work"
        initialLabel="업무 Slack"
        initialAccountLabel="work-team"
        existingAllowlist={{
          allowlistedSenders: ["U_OLD"],
          allowlistedChannels: ["C_OLD"],
          ownerOnlyChat: true,
        }}
        gateBlocked={false}
        onClose={vi.fn()}
        onConnected={onConnected}
      />,
      client,
    );
    fireEvent.click(within(wizard.container).getByTestId("wizard-kind-telegram"));
    expect(
      (within(wizard.container).getByTestId("wizard-label-input") as HTMLInputElement).value,
    ).toBe("");
    fireEvent.change(within(wizard.container).getByTestId("wizard-bot-token"), {
      target: { value: "123456:TOKEN" },
    });
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    expect(
      (within(wizard.container).getByTestId("wizard-allowlist-input") as HTMLInputElement).value,
    ).toBe("");
    fireEvent.click(within(wizard.container).getByTestId("wizard-confirm-policy-checkbox"));
    fireEvent.click(within(wizard.container).getByTestId("wizard-next-btn"));
    fireEvent.click(within(wizard.container).getByTestId("wizard-save-test-btn"));
    await waitFor(() => expect(onConnected).toHaveBeenCalledWith("telegram"));
    expect(capturedUpsert).toMatchObject({
      id: "telegram-primary",
      kind: "telegram",
      label: "Telegram 연결",
      allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
    });
    wizard.unmount();

    renderWithClient(<ChannelsPage initialTab="catalog" />, client, { withRouter: true });
    expect(await screen.findByTestId("connections-channels-panel")).toBeTruthy();
    expect(screen.getByTestId("channels-tab-catalog").getAttribute("aria-selected")).toBe("true");
  });

  it("hides ExternalBotsTab disconnect button when callback is absent and updates selection when pairedBots arrives", () => {
    const { rerender } = renderWithClient(<ExternalBotsTab search="" pairedBots={[]} />);
    expect(screen.getByTestId("external-bot-detail-panel").textContent).toContain(
      "뮤즈봇 (muse.ai)",
    );

    rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[
          {
            botId: "late-bot",
            displayName: "뒤늦게 온 봇",
            providerLabel: "테스트",
            summary: "테스트 요약",
            status: "connected",
            lastActiveLabel: null,
            rooms: [],
          },
        ]}
      />,
    );
    expect(screen.getByTestId("external-bot-detail-panel").textContent).toContain("뒤늦게 온 봇");
    expect(screen.queryByTestId("external-bot-disconnect-btn")).toBeNull();
  });

  it("fails closed without calling startConnectorOAuth when refetch omits or corrupts oauthConfiguredProviders", async () => {
    const startOAuthCalls: string[] = [];
    let refetchIndex = 0;
    const refetchBodies: Array<Record<string, unknown>> = [
      {
        connectors: [],
        mcpConnectors: [],
        oauthConfiguredProviders: ["gmail"],
        gate: { blocked: false, code: null, hostMode: "normal", estop: false },
      },
      {
        connectors: [],
        gate: { blocked: false, code: null, hostMode: "normal", estop: false },
      },
      {
        connectors: [],
        oauthConfiguredProviders: "gmail",
        gate: { blocked: false, code: null, hostMode: "normal", estop: false },
      },
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/oauth/start") && init?.method === "POST") {
          startOAuthCalls.push(url);
          return new Response(
            JSON.stringify({
              state: "st-should-not-happen",
              authorizeUrl: "https://example.test/oauth",
              mode: "loopback",
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/connectors")) {
          const body = refetchBodies[refetchIndex] ?? refetchBodies[refetchBodies.length - 1];
          refetchIndex += 1;
          return new Response(JSON.stringify(body), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const client = makeClient();
    const wizard = renderWithClient(
      <ConnectWizardModal
        open
        initialKind="gmail"
        gateBlocked={false}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
      client,
    );

    await waitFor(() => expect(refetchIndex).toBe(1));
    expect(within(wizard.container).getByTestId("wizard-oauth-connect-btn")).toBeTruthy();

    fireEvent.click(within(wizard.container).getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() =>
      expect(within(wizard.container).getByTestId("wizard-error-banner").textContent).toContain(
        "브라우저 연결 설정 상태를 확인하지 못했어요",
      ),
    );
    expect(startOAuthCalls).toHaveLength(0);

    fireEvent.click(within(wizard.container).getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() => expect(refetchIndex).toBe(3));
    expect(within(wizard.container).getByTestId("wizard-error-banner").textContent).toContain(
      "브라우저 연결 설정 상태를 확인하지 못했어요",
    );
    expect(startOAuthCalls).toHaveLength(0);
    wizard.unmount();
  });

  it("routes WhatsApp connect action to real WhatsApp setup panel instead of opening Gmail wizard", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return new Response(JSON.stringify(DEFAULT_CAPABILITIES_RESPONSE), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          });
        }
        if (url.includes("/api/connectors")) {
          return new Response(
            JSON.stringify({
              connectors: [],
              mcpConnectors: [],
              oauthConfiguredProviders: ["gmail"],
              gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/channels/connectors")) {
          return new Response(
            JSON.stringify({
              connectors: [
                {
                  provider: "whatsapp",
                  connectorId: null,
                  configured: false,
                  enabled: false,
                  mode: "webhook",
                  webhookPath: "/api/channels/connectors/whatsapp/webhook",
                  signatureAlgorithm: "HMAC-SHA256 sha256 (Meta X-Hub-Signature-256)",
                  signatureHeader: "x-hub-signature-256",
                  signatureVerified: false,
                  hasCredentials: false,
                  credentialFingerprint: null,
                  lastInboundAt: null,
                  lastOutboundAt: null,
                  lastError: null,
                  pollingActive: false,
                },
              ],
              recentEvents: [],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const client = makeClient();
    renderWithClient(<ConnectionsHub initialTab="channels" />, client);

    const whatsappRow = await screen.findByTestId("connections-channel-row-whatsapp");
    fireEvent.click(whatsappRow);
    const connectBtn = await screen.findByTestId("connections-channel-connect-btn");
    await waitFor(() => expect((connectBtn as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(connectBtn);

    expect(screen.queryByTestId("connect-wizard-modal")).toBeNull();
    expect(screen.getByTestId("channels-tab-connectors").getAttribute("aria-selected")).toBe(
      "true",
    );
    expect(await screen.findByTestId("connector-card-whatsapp")).toBeTruthy();
    expect(screen.getByTestId("connector-form-whatsapp")).toBeTruthy();
    expect(screen.getByTestId("whatsapp-access-token-input")).toBeTruthy();
  });
});

describe("Settings About versions, device pairing inspection, and open-source notices (#4748, #4749)", () => {
  beforeEach(() => {
    onlineManager.setOnline(true);
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setNavOpen(false);
      useConnectionStore.setState({
        socket: "open",
        auth: "ok",
        disconnected: false,
        hostOriginExpired: false,
        hostInstanceId: "host-a",
        viewOnly: false,
      });
    });
  });

  afterEach(() => {
    onlineManager.setOnline(true);
    act(() => {
      useConnectionStore.setState({
        socket: "open",
        auth: "ok",
        disconnected: false,
        hostOriginExpired: false,
        hostInstanceId: null,
        viewOnly: false,
      });
    });
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("separates server, web bundle, and real CLI versions, prevents false latest on failed/uninstalled/offline/host-replaced states, and triggers 0 mutations on open", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const updateSettingsSpy = vi.spyOn(client, "updateSettings");
    const completeSetupSpy = vi.spyOn(client, "completeSetup");
    const cliTriggerSpy = vi.spyOn(client, "triggerProviderCliUpdate");
    const pairSpy = vi.spyOn(client.network.tailscale, "pair");
    const signOutSpy = vi.spyOn(client.network, "signOutDevice");

    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      serverVersion: "0.7.15",
    });
    vi.spyOn(client, "getUpdates").mockResolvedValue({
      current: "0.7.15",
      latest: "0.7.15",
      updateAvailable: false,
      enabled: true,
      mode: "notify",
      checkedAt: "2026-12-31T04:40:00.000Z",
      error: null,
      command: "pnpm build",
      source: "source",
      state: "idle",
      target: null,
      progress: null,
      installError: null,
      canRestart: false,
      restartCommand: "pnpm dev",
      installed: [],
      rollbackTo: null,
      canRollback: false,
      warning: null,
    });
    vi.spyOn(client, "getSetupStatus").mockResolvedValue({
      checkedAt: "2026-12-31T04:41:00.000Z",
      setupCompleted: true,
      ready: true,
      warnings: [],
      checks: [
        {
          id: "claude",
          label: "Claude CLI",
          state: "error",
          installed: true,
          version: null,
          executablePath: "/usr/local/bin/claude",
          loggedIn: null,
          authMethod: null,
          account: null,
          loginExpiresAt: null,
          message: "버전 조회 시간 초과",
          fix: null,
          durationMs: 1200,
        },
        {
          id: "codex",
          label: "Codex CLI",
          state: "missing",
          installed: false,
          version: null,
          executablePath: null,
          loggedIn: null,
          authMethod: null,
          account: null,
          loginExpiresAt: null,
          message: "실행 파일 없음",
          fix: null,
          durationMs: 40,
        },
      ],
    });

    const { queryClient } = renderWithClient(<AboutSettings webBundleVersion="0.7.10" />, client, {
      withRouter: true,
    });
    setSnapshotHost(queryClient, "host-a");

    await waitFor(() => {
      expect(screen.getByTestId("about-primary-version").textContent).toContain("서버 v0.7.15");
    });
    expect(screen.getByTestId("about-secondary-version").textContent).toContain("웹 번들 v0.7.10");
    expect(screen.getByTestId("about-status-banner").textContent).toContain(
      "웹 번들과 연결된 서버 버전이 달라요",
    );

    const claudeRow = await screen.findByTestId("about-version-row-cli-claude");
    expect(claudeRow.textContent).toContain("확인 실패");
    expect(claudeRow.textContent).not.toContain("최신");

    const codexRow = await screen.findByTestId("about-version-row-cli-codex");
    expect(codexRow.textContent).toContain("미설치");
    expect(within(codexRow).queryByRole("button")).toBeNull();

    expect(updateSettingsSpy).not.toHaveBeenCalled();
    expect(completeSetupSpy).not.toHaveBeenCalled();
    expect(cliTriggerSpy).not.toHaveBeenCalled();
    expect(pairSpy).not.toHaveBeenCalled();
    expect(signOutSpy).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-b" });
    });

    await waitFor(() => {
      expect(screen.getByTestId("about-primary-version").textContent).toContain("서버 확인 불가");
    });
    expect(screen.getByTestId("about-version-row-server").textContent).not.toContain("0.7.15");
    expect(screen.getByTestId("about-version-row-server").textContent).not.toContain("최신");

    act(() => {
      useConnectionStore.setState({ disconnected: true, socket: "closed" });
    });

    await waitFor(() => {
      expect(screen.getByTestId("about-version-badge-server").textContent).toBe("오프라인");
    });
    expect(screen.getByTestId("about-version-row-server").textContent).not.toContain("0.7.15");
    expect(screen.getByTestId("about-version-row-web-bundle").textContent).toContain("v0.7.10");
  });

  it("preserves saved settings and restores focus to About setup button after closing /setup", async () => {
    mockDesktopViewport(1280);
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const completedSnapshot = {
      ...baseSnapshot,
      settings: {
        ...baseSnapshot.settings,
        appearance: {
          ...baseSnapshot.settings.appearance,
          language: "ko" as const,
          theme: "dark" as const,
        },
        setup: { ...baseSnapshot.settings.setup, completed: true },
      },
    };
    vi.spyOn(client, "getSnapshot").mockResolvedValue(completedSnapshot);
    const updateSettingsSpy = vi.spyOn(client, "updateSettings");
    const completeSetupSpy = vi.spyOn(client, "completeSetup");

    const root = createRootRoute({ component: AppShell });
    const settingsRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings/$section",
      component: function SettingsAboutRoute() {
        const { section } = settingsRoute.useParams();
        return <SettingsPage section={section} />;
      },
    });
    const setupRoute = createRoute({
      getParentRoute: () => root,
      path: "/setup",
      component: () => <SetupPage />,
    });
    const router = createRouter({
      routeTree: root.addChildren([settingsRoute, setupRoute]),
      history: createMemoryHistory({
        initialEntries: ["/settings/about"],
        initialIndex: 0,
      }),
    });

    render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const setupLink = await screen.findByTestId("about-go-setup");
    fireEvent.click(setupLink);

    const closeSetupBtn = await screen.findByTestId("setup-close");
    fireEvent.click(closeSetupBtn);

    const returnedSetupLink = await screen.findByTestId("about-go-setup");
    await waitFor(() => {
      expect(document.activeElement).toBe(returnedSetupLink);
    });
    expect(updateSettingsSpy).not.toHaveBeenCalled();
    expect(completeSetupSpy).not.toHaveBeenCalled();
    expect(useLocaleStore.getState().language).toBe("ko");
  });

  it("shows connection requests with scope and expiry, dismisses one without approving or dropping others, and locks read-only users", async () => {
    const client = createMockClient();
    const pairSpy = vi.spyOn(client.network.tailscale, "pair");
    const enableSpy = vi.spyOn(client.network.tailscale, "enable");
    const signOutSpy = vi.spyOn(client.network, "signOutDevice");

    const requests = [
      {
        id: "req-1",
        device: "내 iPhone",
        scope: "mobile:standard",
        expiresAt: new Date(Date.now() + 600_000).toISOString(),
      },
      {
        id: "req-2",
        device: "태블릿 브라우저",
        scope: "mobile:readonly",
        expiresAt: new Date(Date.now() - 60_000).toISOString(),
      },
    ] as const;

    const first = renderWithClient(
      <AboutSettings extraConnectionRequests={requests} readOnlyOverride={false} />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("about-go-pairing"));
    expect(await screen.findByTestId("about-pairing-request-req-1")).toBeTruthy();
    expect(screen.getByTestId("about-pairing-request-req-2").textContent).toContain("만료됨");
    expect(screen.getByTestId("about-pairing-request-req-1").textContent).toContain(
      "mobile:standard",
    );

    fireEvent.click(screen.getByTestId("about-dismiss-request-req-1"));
    expect(screen.queryByTestId("about-pairing-request-req-1")).toBeNull();
    expect(screen.getByTestId("about-pairing-request-req-2")).toBeTruthy();
    expect(screen.getByTestId("about-pairing-status").textContent).toContain("실제 승인 0건");
    expect(pairSpy).not.toHaveBeenCalled();
    expect(enableSpy).not.toHaveBeenCalled();
    expect(signOutSpy).not.toHaveBeenCalled();
    first.unmount();

    act(() => {
      useConnectionStore.setState({ viewOnly: true });
    });
    const readonlyView = renderWithClient(
      <>
        <AboutSettings extraConnectionRequests={requests} />
        <NetworkSettings />
      </>,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("about-go-pairing"));
    const dismissBtn = (await screen.findByTestId(
      "about-dismiss-request-req-1",
    )) as HTMLButtonElement;
    expect(dismissBtn.disabled).toBe(true);
    expect(await screen.findByTestId("tailscale-remote-readonly")).toBeTruthy();
    readonlyView.unmount();
  });

  it("opens real bundled THIRD_PARTY_NOTICES.txt offline, searches packages without side effects, and distinguishes missing, unsupported, and mismatch states", async () => {
    const repoNotices = readFileSync(
      resolve(import.meta.dirname, "../../../THIRD_PARTY_NOTICES.txt"),
      "utf8",
    );
    const writeClipboard = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    const client = createMockClient();
    const updateSettingsSpy = vi.spyOn(client, "updateSettings");

    act(() => {
      useConnectionStore.setState({ disconnected: true, socket: "closed" });
    });
    const offlineView = renderWithClient(<AboutSettings webBundleVersion="0.7.10" />, client, {
      withRouter: true,
    });

    expect((await screen.findByTestId("about-privacy-policy-status")).textContent).toBe("미확인");
    fireEvent.click(screen.getByTestId("about-open-notices"));
    expect(await screen.findByTestId("about-notices-section")).toBeTruthy();
    expect(screen.getByTestId("about-notice-upstreams").textContent).toContain(
      "CodeDen Upstream Notice",
    );

    const searchInput = screen.getByTestId("about-notice-search") as HTMLInputElement;
    fireEvent.change(searchInput, { target: { value: "react@19" } });
    expect(screen.getByTestId("about-notice-list").textContent).toContain("react@19.3.1");

    fireEvent.change(searchInput, { target: { value: "serde" } });
    expect(screen.getByTestId("about-notice-list").textContent).toContain("serde@1.0.229");

    fireEvent.click(screen.getByTestId("about-notice-mode-raw"));
    const rawPre = screen.getByTestId("about-notices-raw");
    expect(rawPre.textContent).toContain("serde@1.0.229");
    expect(repoNotices).toContain("serde@1.0.229");

    expect(writeClipboard).not.toHaveBeenCalled();
    expect(updateSettingsSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
    offlineView.unmount();

    act(() => {
      useConnectionStore.setState({ disconnected: false, socket: "open" });
    });
    const missingView = renderWithClient(
      <AboutSettings
        initialView="notices"
        loadDeployedNotice={async () => ({ kind: "missing", reason: "HTTP 404" })}
      />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByTestId("about-notice-missing-empty")).toBeTruthy();
    expect(screen.getByTestId("about-notice-state-badge").textContent).toBe("파일 없음");
    missingView.unmount();

    const unsupportedView = renderWithClient(
      <AboutSettings initialView="notices" noticeSupport="unsupported" />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByTestId("about-notice-unsupported-empty")).toBeTruthy();
    expect(screen.getByTestId("about-notice-state-badge").textContent).toBe("미지원 환경");
    unsupportedView.unmount();

    const errorView = renderWithClient(
      <AboutSettings
        initialView="notices"
        loadDeployedNotice={async () => ({ kind: "error", reason: "HTTP 500" })}
      />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByTestId("about-notice-error-empty")).toBeTruthy();
    expect(screen.getByTestId("about-notice-state-badge").textContent).toBe("확인 실패");
    errorView.unmount();

    const mismatchView = renderWithClient(
      <AboutSettings
        initialView="notices"
        webBundleVersion="0.7.10"
        loadDeployedNotice={async () => ({
          kind: "ok",
          text: `${repoNotices}\n- stale-pkg@0.0.1 (MIT)\n`,
          versionHeader: "0.7.9",
        })}
      />,
      client,
      { withRouter: true },
    );
    await waitFor(() =>
      expect(screen.getByTestId("about-notice-state-badge").textContent).toBe("버전 불일치"),
    );
    expect(screen.getByTestId("about-notice-status-banner")).toBeTruthy();
    mismatchView.unmount();
  });

  it("blocks stale host data when snapshot host is cleared to null and environment fails, and never marks unverified updates latest", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      serverVersion: "0.7.15",
    });
    const getUpdatesSpy = vi.spyOn(client, "getUpdates").mockResolvedValueOnce({
      current: "0.7.15",
      latest: "0.7.15",
      updateAvailable: false,
      enabled: true,
      mode: "notify",
      checkedAt: "2026-12-31T04:40:00.000Z",
      error: null,
      command: "pnpm build",
      source: "source",
      state: "idle",
      target: null,
      progress: null,
      installError: null,
      canRestart: false,
      restartCommand: "pnpm dev",
      installed: [],
      rollbackTo: null,
      canRollback: false,
      warning: null,
      cliUpdateSummary: [
        {
          provider: "claude",
          currentVersion: "1.2.3",
          latestVersion: "1.2.3",
          displayState: "up_to_date",
          checkedAt: "2026-12-31T04:40:00.000Z",
        },
      ],
    });
    getUpdatesSpy.mockRejectedValue(new Error("environment unavailable"));
    vi.spyOn(client, "getSetupStatus").mockRejectedValue(new Error("setup unavailable"));

    const { queryClient } = renderWithClient(<AboutSettings webBundleVersion="0.7.10" />, client, {
      withRouter: true,
    });
    setSnapshotHost(queryClient, "host-a", "2026-12-31T04:45:00.000Z");

    await waitFor(() => {
      expect(screen.getByTestId("about-primary-version").textContent).toContain("서버 v0.7.15");
    });

    act(() => {
      setSnapshotHost(queryClient, null);
      useConnectionStore.setState({ hostInstanceId: "host-b" });
    });

    await waitFor(() => {
      expect(screen.getByTestId("about-primary-version").textContent).toContain("서버 확인 불가");
    });
    expect(screen.getByTestId("about-version-row-server").textContent).not.toContain("0.7.15");
    expect(screen.getByTestId("update-check-status-text").textContent).not.toContain("최신");
    expect(screen.queryByTestId("about-version-row-cli-claude")).toBeNull();
  });

  it("classifies CLI summary unavailable/unknown as failed/unverified and uses snapshot timestamp only", () => {
    const vm = resolveAboutVersions({
      isKo: true,
      webBundleVersion: "0.7.10",
      activeHostId: "host-a",
      snapshotHostId: "host-a",
      snapshotServerVersion: "0.7.15",
      snapshotCheckedAt: "2026-12-31T05:00:00.000Z",
      online: true,
      connectionLost: false,
      hostOriginExpired: false,
      readOnly: false,
      updateHostId: "host-a",
      updateStatus: {
        current: "",
        latest: "0.7.15",
        updateAvailable: false,
        enabled: true,
        mode: "notify",
        checkedAt: "2026-12-31T01:00:00.000Z",
        error: null,
        command: "pnpm build",
        source: "source",
        state: "idle",
        target: null,
        progress: null,
        installError: null,
        canRestart: false,
        restartCommand: "pnpm dev",
        installed: [],
        rollbackTo: null,
        canRollback: false,
        warning: null,
        cliUpdateSummary: [
          {
            provider: "claude",
            currentVersion: "1.2.3",
            latestVersion: null,
            displayState: "unavailable",
            checkedAt: "2026-12-31T01:00:00.000Z",
          },
          {
            provider: "codex",
            currentVersion: "2.0.0",
            latestVersion: null,
            displayState: "unknown",
            checkedAt: "2026-12-31T01:00:00.000Z",
          },
          {
            provider: "gemini",
            currentVersion: "3.0.0",
            latestVersion: null,
            displayState: "unsupported_install_method",
            checkedAt: "2026-12-31T01:00:00.000Z",
          },
        ],
      },
    });
    const serverRow = vm.items.find((item) => item.id === "server");
    expect(serverRow?.checkedAt).toBe("2026-12-31T05:00:00.000Z");

    const claude = vm.items.find((item) => item.id === "cli-claude");
    expect(claude?.state).toBe("bad");
    expect(claude?.badge).toBe("확인 실패");

    const codex = vm.items.find((item) => item.id === "cli-codex");
    expect(codex?.state).toBe("neutral");
    expect(codex?.badge).toBe("미확인");

    const gemini = vm.items.find((item) => item.id === "cli-gemini");
    expect(gemini?.state).toBe("neutral");
    expect(gemini?.badge).toBe("미확인");
  });

  it("shows open request without details on pairing_open and locks pairing controls when owner access fails closed", async () => {
    const client = createMockClient();
    const tailscaleSpy = vi.spyOn(client.network.tailscale, "status").mockResolvedValue({
      featureEnabled: true,
      state: "pairing_open",
      enabled: true,
      magicDnsName: "desk.tail.ts.net",
      servePort: 443,
      baseUrl: "https://desk.tail.ts.net",
      tsIngressPort: 443,
      activePairing: null,
      pairedDeviceCount: 0,
      lastError: null,
    });

    const openView = renderWithClient(<AboutSettings initialView="pairing" />, client, {
      withRouter: true,
    });
    expect(await screen.findByTestId("about-pairing-open-unverified")).toBeTruthy();
    expect(screen.queryByTestId("about-pairing-empty")).toBeNull();
    expect(screen.getByTestId("about-pairing-open-unverified").textContent).toContain(
      "열린 요청 있음 · 상세 확인 불가",
    );
    openView.unmount();

    tailscaleSpy.mockClear();
    vi.spyOn(client.diagnostics, "getRealtimeAuthContext").mockRejectedValue(
      new Error("auth unavailable"),
    );
    const lockedView = renderWithClient(
      <AboutSettings
        initialView="pairing"
        extraConnectionRequests={[
          {
            id: "req-lock",
            device: "잠금 테스트 기기",
            scope: "mobile:readonly",
            expiresAt: new Date(Date.now() + 600_000).toISOString(),
          },
        ]}
      />,
      client,
      { withRouter: true },
    );
    const dismissBtn = (await screen.findByTestId(
      "about-dismiss-request-req-lock",
    )) as HTMLButtonElement;
    expect(dismissBtn.disabled).toBe(true);
    expect(tailscaleSpy).not.toHaveBeenCalled();
    lockedView.unmount();
  });

  it("distinguishes checking from host replacement on null snapshot host, hides open-without-details after dismissing activePairing, marks offline pairing unverified, and keeps tailscale locked until new host auth resolves", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      serverVersion: "0.7.15",
    });
    const updatesSpy = vi
      .spyOn(client, "getUpdates")
      .mockImplementation(() => new Promise(() => {}));

    const checkingView = renderWithClient(<AboutSettings webBundleVersion="0.7.10" />, client, {
      withRouter: true,
    });
    await waitFor(() => {
      expect(screen.getByTestId("about-primary-version").textContent).toContain("서버 v0.7.15");
    });

    act(() => {
      setSnapshotHost(checkingView.queryClient, null);
    });
    await waitFor(() => {
      expect(screen.getByTestId("about-version-badge-server").textContent).toBe("확인 중");
    });
    expect(screen.queryByTestId("about-status-banner")?.textContent ?? "").not.toContain(
      "서버가 교체되어",
    );

    act(() => {
      setSnapshotHost(checkingView.queryClient, "host-a", "2026-12-31T05:00:00.000Z");
    });
    await waitFor(() => {
      expect(screen.getByTestId("about-primary-version").textContent).toContain("서버 v0.7.15");
    });
    checkingView.unmount();
    updatesSpy.mockRestore();

    const activePairSpy = vi.spyOn(client.network.tailscale, "status").mockResolvedValue({
      featureEnabled: true,
      state: "pairing_open",
      enabled: true,
      magicDnsName: "desk.tail.ts.net",
      servePort: 443,
      baseUrl: "https://desk.tail.ts.net",
      tsIngressPort: 443,
      activePairing: {
        pairId: "pair-1",
        scope: "mobile:readonly",
        expiresAt: new Date(Date.now() + 600_000).toISOString(),
      },
      pairedDeviceCount: 0,
      lastError: null,
    });
    const dismissView = renderWithClient(<AboutSettings initialView="pairing" />, client, {
      withRouter: true,
    });
    const dismissBtn = await screen.findByTestId("about-dismiss-request-pair-1");
    fireEvent.click(dismissBtn);
    expect(screen.queryByTestId("about-pairing-open-unverified")).toBeNull();
    expect(screen.getByTestId("about-pairing-dismissed-open")).toBeTruthy();

    act(() => {
      useConnectionStore.setState({ disconnected: true, socket: "closed" });
    });
    expect(await screen.findByTestId("about-pairing-unverified")).toBeTruthy();
    expect(screen.queryByTestId("about-pairing-empty")).toBeNull();

    act(() => {
      useConnectionStore.setState({ disconnected: false, socket: "open" });
    });
    const callsOnHostA = activePairSpy.mock.calls.length;
    vi.spyOn(client.diagnostics, "getRealtimeAuthContext").mockImplementationOnce(
      () => new Promise(() => {}),
    );
    act(() => {
      setSnapshotHost(dismissView.queryClient, null);
      useConnectionStore.setState({ hostInstanceId: "host-b" });
    });
    await waitFor(() => {
      expect(screen.getByTestId("about-pairing-unverified")).toBeTruthy();
    });
    expect(activePairSpy.mock.calls.length).toBe(callsOnHostA);
    dismissView.unmount();
  });
});
