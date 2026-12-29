import type { McpCatalogEntry, McpMarketplaceInstallView } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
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
import { AppShell } from "@/components/shell/app-shell";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { ChannelsPage } from "@/routes/channels";
import { SettingsPage } from "@/routes/settings";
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
