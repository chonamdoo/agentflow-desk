import {
  ConnectionsCapabilitiesResponseSchema,
  ExternalPairedBotsListResponseSchema,
  IssueExternalBotPairingCodeRequestSchema,
  IssueExternalBotPairingCodeResponseSchema,
  PairExternalBotRequestSchema,
  PairExternalBotResponseSchema,
  RevokeExternalBotResponseSchema,
} from "@codeden/contracts";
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
import {
  checkExternalBotRoomAccess,
  ConnectionsApiError,
  externalBotRoomNamesQuery,
  issueExternalBotPairingCode,
  pairExternalBot,
} from "@/components/connections/connections-api";
import { ConnectionsHub } from "@/components/connections/connections-hub";
import {
  channelDefinitionById,
  formatExternalBotErrorKo,
  mapExternalPairedBotToEntry,
  resolveEffectiveChannelDef,
} from "@/components/connections/connections-model";
import { ExternalBotsTab } from "@/components/connections/external-bots-tab";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { createAppRouter } from "@/router";
import { ChannelsPage } from "@/routes/channels";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const SERVER_CAPABILITIES_FIXTURE = {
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

function makeBotFixture(overrides: Record<string, unknown> = {}) {
  return {
    botId: "muse-ai",
    displayName: "뮤즈봇",
    role: "글쓰기 보조",
    avatar: "muse",
    color: "#3B82F6",
    providerId: "muse_ai",
    endpointUrl: "https://external.example.invalid/muse",
    allowedRoomIds: ["room-1"],
    pairingEpoch: 1,
    status: "active",
    removed: false,
    availability: { status: "ready" },
    statusCode: "ready",
    statusLabelKo: "연결됨",
    retryAfterMs: null,
    resetsAtMs: null,
    revokedAtMs: null,
    createdAtMs: 1700000000000,
    updatedAtMs: 1700000001000,
    writeMode: "read_only",
    toolPolicy: "no_tools",
    hostAccess: "no_host_access",
    securityLocks: {
      readOnly: true,
      noTools: true,
      noHostAccess: true,
      writeMode: "read_only",
      toolPolicy: "no_tools",
      hostAccess: "no_host_access",
    },
    ...overrides,
  };
}

function makeClient() {
  const base = createMockClient();
  return {
    ...base,
    mcpMarketplace: {
      ...base.mcpMarketplace,
      catalog: vi.fn(async () => ({
        entries: [],
        source: "builtin" as const,
        currentHostKind: "local_mac" as const,
        remoteUpdatedAt: null,
      })),
      installs: vi.fn(async () => ({ installs: [] })),
    },
  };
}

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

describe("P1-05 live connections capabilities & external paired bots wiring", () => {
  beforeEach(() => {
    localStorage.clear();
    sessionStorage.clear();
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    act(() => {
      useConnectionStore.setState({
        socket: "connecting",
        auth: "unknown",
        disconnected: false,
      });
    });
  });

  it("parses exact server JSON fixtures strictly and rejects unknown keys or escalated permissions", () => {
    expect(ConnectionsCapabilitiesResponseSchema.safeParse(SERVER_CAPABILITIES_FIXTURE).success).toBe(
      true,
    );
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        extraKey: true,
      }).success,
    ).toBe(false);
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        externalBots: {
          ...SERVER_CAPABILITIES_FIXTURE.externalBots,
          secret: "nope",
        },
      }).success,
    ).toBe(false);

    const botList = {
      bots: [
        makeBotFixture(),
        makeBotFixture({
          botId: "quota-bot",
          availability: { status: "quota_cooldown", resetsAtMs: 1700000180000 },
          statusCode: "quota_cooldown",
          retryAfterMs: 180000,
          resetsAtMs: 1700000180000,
        }),
        makeBotFixture({
          botId: "sub-bot",
          availability: { status: "subscription_suspended", reason: "no_active_plan" },
          statusCode: "subscription_suspended",
        }),
        makeBotFixture({
          botId: "auth-bot",
          availability: { status: "auth_expired" },
          statusCode: "auth_expired",
        }),
        makeBotFixture({
          botId: "revoked-bot",
          status: "revoked",
          removed: true,
          availability: { status: "revoked" },
          statusCode: "revoked",
          revokedAtMs: 1700000200000,
        }),
      ],
    };
    expect(ExternalPairedBotsListResponseSchema.safeParse(botList).success).toBe(true);
    expect(
      ExternalPairedBotsListResponseSchema.safeParse({
        bots: [makeBotFixture({ unexpected: 1 })],
      }).success,
    ).toBe(false);
    expect(
      ExternalPairedBotsListResponseSchema.safeParse({
        bots: [
          makeBotFixture({
            securityLocks: {
              readOnly: false,
              noTools: true,
              noHostAccess: true,
              writeMode: "read_only",
              toolPolicy: "no_tools",
              hostAccess: "no_host_access",
            },
          }),
        ],
      }).success,
    ).toBe(false);

    expect(
      IssueExternalBotPairingCodeResponseSchema.safeParse({
        codeId: "code-1234",
        code: "pb_code_secret",
        grantType: "urn:nara:bot-pairing",
        targetBotId: null,
        codeChallengeS256: null,
        allowedRoomIds: ["room-1"],
        issuedAtMs: 1700000000000,
        expiresAtMs: 1700000600000,
      }).success,
    ).toBe(true);
    expect(
      PairExternalBotResponseSchema.safeParse({
        botId: "muse-ai",
        pairingEpoch: 1,
        tokenFamilyId: "fam-1",
        accessToken: "pb_at_1",
        accessExpiresAtMs: 1700000900000,
        refreshToken: "pb_rt_1",
        refreshExpiresAtMs: 1700604800000,
        writeMode: "read_only",
        toolPolicy: "no_tools",
        hostAccess: "no_host_access",
        securityLocks: {
          readOnly: true,
          noTools: true,
          noHostAccess: true,
          writeMode: "read_only",
          toolPolicy: "no_tools",
          hostAccess: "no_host_access",
        },
      }).success,
    ).toBe(true);
    expect(
      RevokeExternalBotResponseSchema.safeParse({
        bot: makeBotFixture({
          status: "revoked",
          removed: true,
          availability: { status: "revoked" },
          statusCode: "revoked",
          revokedAtMs: 1700000300000,
        }),
      }).success,
    ).toBe(true);
    const rosterOnlyBot = makeBotFixture({
      status: "revoked",
      removed: true,
      availability: { status: "revoked" },
      statusCode: "revoked",
      revokedAtMs: 1700000300000,
    }) as Record<string, unknown>;
    delete rosterOnlyBot.createdAtMs;
    delete rosterOnlyBot.updatedAtMs;
    expect(RevokeExternalBotResponseSchema.safeParse({ bot: rosterOnlyBot }).success).toBe(true);
  });

  it("applies server capabilities per account (Gmail send vs read-only, Threads publish vs read-only, IMAP read-only, X/LinkedIn receive false, WhatsApp receive true)", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(SERVER_CAPABILITIES_FIXTURE);
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [
              {
                id: "gmail-send",
                kind: "gmail",
                label: "발송 가능 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:g1",
                accountLabel: "send@studio.kr",
                scopes: [
                  "https://www.googleapis.com/auth/gmail.readonly",
                  "https://www.googleapis.com/auth/gmail.send",
                ],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "gmail-ro",
                kind: "gmail",
                label: "읽기 전용 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:g2",
                accountLabel: "ro@studio.kr",
                scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "threads-pub",
                kind: "threads",
                label: "게시 가능 Threads",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:t1",
                accountLabel: "@pub",
                scopes: ["threads_basic", "threads_content_publish"],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "threads-ro",
                kind: "threads",
                label: "읽기 전용 Threads",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:t2",
                accountLabel: "@ro",
                scopes: ["threads_basic"],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "imap-1",
                kind: "imap_smtp",
                label: "IMAP",
                transportMode: "imap_smtp",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:i1",
                accountLabel: "imap@studio.kr",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
            ],
            mcpConnectors: [],
            oauthConfiguredProviders: ["gmail", "threads"],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());

    fireEvent.click(await screen.findByTestId("connections-channel-row-gmail-send"));
    let detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("gmail-approval-locked-switch")).toBeTruthy();
    expect(within(detail).queryByTestId("gmail-readonly-notice")).toBeNull();

    fireEvent.click(screen.getByTestId("connections-channel-row-gmail-ro"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("gmail-readonly-notice")).toBeTruthy();
    expect(within(detail).queryByTestId("gmail-approval-locked-switch")).toBeNull();
    expect(detail.textContent).toContain("읽기 전용");

    fireEvent.click(screen.getByTestId("connections-channel-row-threads-pub"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).queryByTestId("threads-readonly-notice")).toBeNull();
    expect(detail.textContent).toContain("승인 후 게시");

    fireEvent.click(screen.getByTestId("connections-channel-row-threads-ro"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("threads-readonly-notice")).toBeTruthy();
    expect(detail.textContent).toContain("게시 권한 없음");

    fireEvent.click(screen.getByTestId("connections-channel-row-imap-1"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("imap-readonly-notice")).toBeTruthy();

    fireEvent.click(screen.getByTestId("connections-channel-row-x"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("channel-receive-unsupported-notice")).toBeTruthy();
    expect(detail.textContent).toContain("메시지 수신 미지원");

    fireEvent.click(screen.getByTestId("connections-channel-row-linkedin"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("channel-receive-unsupported-notice")).toBeTruthy();
    expect(detail.textContent).toContain("메시지 수신 미지원");

    fireEvent.click(screen.getByTestId("connections-channel-row-whatsapp"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).queryByTestId("channel-receive-unsupported-notice")).toBeNull();
    expect(detail.textContent).toContain("메시지 수신");
  });

  it("falls back only on 404 and fails closed on 5xx and malformed 200 JSON for capabilities", async () => {
    let capStatus = 404;
    let capBody: unknown = { error: { code: "not_found", message: "missing" } };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(capBody, capStatus);
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    const view404 = renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());
    await waitFor(() =>
      expect((screen.getByTestId("channels-open-wizard-btn") as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );
    expect(screen.queryByTestId("connections-capabilities-error")).toBeNull();
    view404.unmount();

    capStatus = 500;
    capBody = { error: { code: "internal", message: "boom" } };
    const view500 = renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());
    expect(await screen.findByTestId("connections-capabilities-error")).toBeTruthy();
    expect((screen.getByTestId("channels-open-wizard-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    view500.unmount();

    capStatus = 200;
    capBody = { channels: "broken" };
    const viewMalformed = renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());
    expect(await screen.findByTestId("connections-capabilities-error")).toBeTruthy();
    expect((screen.getByTestId("channels-open-wizard-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    viewMalformed.unmount();

    capStatus = 200;
    capBody = {
      ...SERVER_CAPABILITIES_FIXTURE,
      remoteRelay: {
        enabled: true,
        connected: true,
        state: "connected",
        defaultScope: "mobile:readonly",
        readOnlyDefault: true,
        optInDefaultOff: true,
        requiresVerifiedSession: true,
        activeSessions: 2,
        supportsHostMode: true,
        krOnly: true,
      },
    };
    const viewRelay = renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());
    await waitFor(() =>
      expect((screen.getByTestId("channels-open-wizard-btn") as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );
    expect(screen.queryByTestId("connections-capabilities-error")).toBeNull();
    viewRelay.unmount();
  });

  it("shows honest feature-disabled, owner-required, and fail-closed error states in external bots tab", async () => {
    let botsResp = () =>
      jsonResponse(
        { error: { code: "feature_disabled", message: "external paired bot bridge is disabled" } },
        403,
      );
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(SERVER_CAPABILITIES_FIXTURE);
        }
        if (url.includes("/api/external-bots")) {
          return botsResp();
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    const disabledView = renderWithClient(
      <ConnectionsHub initialTab="external-bots" />,
      makeClient(),
    );
    expect(await screen.findByTestId("external-bots-disabled")).toBeTruthy();
    expect(
      (screen.getByTestId("external-bot-open-pairing-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    disabledView.unmount();

    botsResp = () =>
      jsonResponse(
        { error: { code: "local_confirmation_required", message: "Local owner required" } },
        403,
      );
    const ownerView = renderWithClient(<ConnectionsHub initialTab="external-bots" />, makeClient());
    expect(await screen.findByTestId("external-bots-owner-required")).toBeTruthy();
    expect(
      (screen.getByTestId("external-bot-open-pairing-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    ownerView.unmount();

    botsResp = () => jsonResponse({ bots: "bad-shape" }, 200);
    const errorView = renderWithClient(<ConnectionsHub initialTab="external-bots" />, makeClient());
    expect(await screen.findByTestId("external-bots-error")).toBeTruthy();
    expect(screen.getByTestId("external-bots-retry-btn")).toBeTruthy();
    expect(
      (screen.getByTestId("external-bot-open-pairing-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    errorView.unmount();
  });

  it("renders natural Korean fault badges, runs pairing code mint/pair without localStorage persistence, revokes with busy guard, and fails closed on refetch error", async () => {
    let botsState = [
      makeBotFixture({
        botId: "sub-bot",
        displayName: "구독 중지 봇",
        availability: { status: "subscription_suspended", reason: "no_plan" },
        statusCode: "subscription_suspended",
      }),
      makeBotFixture({
        botId: "auth-bot",
        displayName: "인증 만료 봇",
        availability: { status: "auth_expired" },
        statusCode: "auth_expired",
      }),
      makeBotFixture({
        botId: "quota-bot",
        displayName: "한도 초과 봇",
        availability: { status: "quota_cooldown", resetsAtMs: Date.now() + 180_000 },
        statusCode: "quota_cooldown",
        retryAfterMs: 180_000,
        resetsAtMs: Date.now() + 180_000,
      }),
      makeBotFixture({
        botId: "revoked-bot",
        displayName: "해제된 봇",
        status: "revoked",
        removed: true,
        availability: { status: "revoked" },
        statusCode: "revoked",
        revokedAtMs: Date.now() - 10_000,
      }),
    ];
    let failBotsFetch = false;
    let revokeCount = 0;
    let resolveRevoke: (() => void) | null = null;
    const capturedMintBodies: unknown[] = [];
    const capturedPairBodies: unknown[] = [];
    const copySpy = vi.fn(async () => {});
    Object.defineProperty(window, "isSecureContext", { configurable: true, value: true });
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: copySpy },
    });

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse({
            ...SERVER_CAPABILITIES_FIXTURE,
            externalBots: {
              ...SERVER_CAPABILITIES_FIXTURE.externalBots,
              pairingSupported: true,
              optInDefaultOff: false,
            },
          });
        }
        if (url.endsWith("/api/external-bots/pairing-codes") && init?.method === "POST") {
          capturedMintBodies.push(JSON.parse(String(init.body ?? "{}")));
          return jsonResponse(
            {
              codeId: "code-abc123",
              code: "pb_code_one_time_secret_1234",
              grantType: "urn:nara:bot-pairing",
              targetBotId: null,
              codeChallengeS256: null,
              allowedRoomIds: ["room-1", "room-2"],
              issuedAtMs: Date.now(),
              expiresAtMs: Date.now() + 300_000,
            },
            201,
          );
        }
        if (url.endsWith("/api/external-bots/pair") && init?.method === "POST") {
          const payload = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
          capturedPairBodies.push(payload);
          botsState = [
            makeBotFixture({
              botId: String(payload.botId),
              displayName: String(payload.displayName),
              role: String(payload.role),
              providerId: String(payload.providerId ?? "muse_ai"),
              allowedRoomIds: ["room-1", "room-2"],
            }),
            ...botsState,
          ];
          return jsonResponse({
            botId: String(payload.botId),
            pairingEpoch: 1,
            tokenFamilyId: "fam-99",
            accessToken: "pb_at_super_secret",
            accessExpiresAtMs: Date.now() + 900_000,
            refreshToken: "pb_rt_super_secret",
            refreshExpiresAtMs: Date.now() + 86_400_000,
            writeMode: "read_only",
            toolPolicy: "no_tools",
            hostAccess: "no_host_access",
            securityLocks: {
              readOnly: true,
              noTools: true,
              noHostAccess: true,
              writeMode: "read_only",
              toolPolicy: "no_tools",
              hostAccess: "no_host_access",
            },
          });
        }
        if (url.endsWith("/api/external-bots/new-muse/revoke") && init?.method === "POST") {
          revokeCount += 1;
          await new Promise<void>((resolve) => {
            resolveRevoke = resolve;
          });
          botsState = botsState.map((b) =>
            b.botId === "new-muse"
              ? makeBotFixture({
                  ...b,
                  status: "revoked",
                  removed: true,
                  availability: { status: "revoked" },
                  statusCode: "revoked",
                  pairingEpoch: 2,
                  revokedAtMs: Date.now(),
                })
              : b,
          );
          return jsonResponse({ bot: botsState.find((b) => b.botId === "new-muse") });
        }
        if (url.endsWith("/api/external-bots")) {
          if (failBotsFetch) {
            return jsonResponse({ error: { code: "internal", message: "db error" } }, 500);
          }
          return jsonResponse({ bots: botsState });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    renderWithClient(<ConnectionsHub initialTab="external-bots" />, makeClient());

    const panel = await screen.findByTestId("connections-external-bots-panel");
    expect((await screen.findByTestId("external-bot-status-sub-bot")).textContent).toBe("구독 중지");
    expect(screen.getByTestId("external-bot-status-auth-bot").textContent).toBe("다시 로그인 필요");
    expect(screen.getByTestId("external-bot-status-quota-bot").textContent).toBe("3분 뒤 다시 시도");
    expect(screen.getByTestId("external-bot-status-revoked-bot").textContent).toBe("연결 끊김");
    expect(panel.textContent).not.toContain("쿨다운");
    expect(panel.textContent).not.toContain("바인딩");
    expect(panel.textContent).not.toContain("executed=false");

    fireEvent.click(screen.getByTestId("external-bot-row-revoked-bot"));
    expect(screen.queryByTestId("external-bot-disconnect-btn")).toBeNull();

    fireEvent.click(screen.getByTestId("external-bot-open-pairing-btn"));
    fireEvent.change(screen.getByTestId("external-bot-room-ids-input"), {
      target: { value: "room-1, room-2" },
    });
    fireEvent.click(screen.getByTestId("external-bot-mint-code-btn"));

    const issuedCodeEl = await screen.findByTestId("external-bot-issued-code");
    expect(issuedCodeEl.textContent).toBe("pb_code_one_time_secret_1234");
    expect(screen.getByTestId("external-bot-code-expiry").textContent).toContain("남음");
    expect(capturedMintBodies).toEqual([{ allowedRoomIds: ["room-1", "room-2"] }]);

    fireEvent.click(screen.getByTestId("external-bot-copy-code-btn"));
    await waitFor(() => expect(copySpy).toHaveBeenCalledWith("pb_code_one_time_secret_1234"));

    fireEvent.change(screen.getByTestId("external-bot-pair-id-input"), {
      target: { value: "new-muse" },
    });
    fireEvent.change(screen.getByTestId("external-bot-pair-name-input"), {
      target: { value: "새 뮤즈봇" },
    });
    fireEvent.change(screen.getByTestId("external-bot-pair-role-input"), {
      target: { value: "문서 요약" },
    });
    fireEvent.click(screen.getByTestId("external-bot-pair-submit-btn"));

    await screen.findByTestId("external-bot-row-new-muse");
    expect(capturedPairBodies[0]).toMatchObject({
      grantType: "urn:nara:bot-pairing",
      code: "pb_code_one_time_secret_1234",
      botId: "new-muse",
      displayName: "새 뮤즈봇",
      role: "문서 요약",
      providerId: "muse_ai",
    });
    expect(screen.queryByTestId("external-bot-issued-code")).toBeNull();
    const localSnapshot = JSON.stringify(Object.entries(localStorage));
    const sessionSnapshot = JSON.stringify(Object.entries(sessionStorage));
    for (const secret of [
      "pb_code_one_time_secret_1234",
      "pb_at_super_secret",
      "pb_rt_super_secret",
    ]) {
      expect(localSnapshot).not.toContain(secret);
      expect(sessionSnapshot).not.toContain(secret);
    }
    expect(localStorage.getItem("pb_code")).toBeNull();

    fireEvent.click(screen.getByTestId("external-bot-row-new-muse"));
    fireEvent.click(screen.getByTestId("external-bot-disconnect-btn"));
    const confirmBtn = screen.getByTestId("external-bot-disconnect-confirm") as HTMLButtonElement;
    fireEvent.click(confirmBtn);
    await waitFor(() => expect(confirmBtn.disabled).toBe(true));
    fireEvent.click(confirmBtn);
    expect(revokeCount).toBe(1);

    await act(async () => {
      resolveRevoke?.();
    });

    await waitFor(() =>
      expect(screen.getByTestId("external-bot-status-new-muse").textContent).toBe("연결 끊김"),
    );

    failBotsFetch = true;
    fireEvent.click(screen.getByTestId("connections-refresh-btn"));
    expect(await screen.findByTestId("external-bots-error")).toBeTruthy();
    expect(
      (screen.getByTestId("external-bot-open-pairing-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("rejects empty/duplicate capabilities, validates PKCE discriminated union, enforces server-parity rules, and accepts 33-emoji displayName", () => {
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        channels: [],
      }).success,
    ).toBe(false);
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        channels: [SERVER_CAPABILITIES_FIXTURE.channels[0], SERVER_CAPABILITIES_FIXTURE.channels[0]],
      }).success,
    ).toBe(false);
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        mcp: { ...SERVER_CAPABILITIES_FIXTURE.mcp, scopeModes: [] },
      }).success,
    ).toBe(false);
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        externalBots: {
          ...SERVER_CAPABILITIES_FIXTURE.externalBots,
          fixedSecurityLocks: ["read_only", "read_only"],
        },
      }).success,
    ).toBe(false);
    expect(
      ConnectionsCapabilitiesResponseSchema.safeParse({
        ...SERVER_CAPABILITIES_FIXTURE,
        externalBots: {
          ...SERVER_CAPABILITIES_FIXTURE.externalBots,
          catalog: [
            { id: "muse_ai", status: "planned" },
            { id: "MUSE_AI", status: "available" },
          ],
        },
      }).success,
    ).toBe(false);

    const validVerifier = "a".repeat(43);
    const validChallenge = "b".repeat(43);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "urn:nara:bot-pairing",
        code: "pb_code_abc",
        botId: "muse-bot",
        displayName: "뮤즈봇",
        role: "보조",
        codeVerifier: validVerifier,
      }).success,
    ).toBe(false);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "authorization_code",
        code: "pb_code_abc",
        botId: "muse-bot",
        displayName: "뮤즈봇",
        role: "보조",
      }).success,
    ).toBe(false);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "authorization_code",
        code: "pb_code_abc",
        botId: "muse-bot",
        displayName: "뮤즈봇",
        role: "보조",
        codeVerifier: validVerifier,
        codeChallengeS256: validChallenge,
      }).success,
    ).toBe(true);
    expect(
      IssueExternalBotPairingCodeRequestSchema.safeParse({
        allowedRoomIds: ["room-1"],
        codeChallengeS256: "bad+challenge==",
      }).success,
    ).toBe(false);
    expect(
      IssueExternalBotPairingCodeRequestSchema.safeParse({
        allowedRoomIds: ["room with space"],
      }).success,
    ).toBe(false);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "urn:nara:bot-pairing",
        code: "pb_code_abc",
        botId: "owner",
        displayName: "예약됨",
        role: "보조",
      }).success,
    ).toBe(false);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "urn:nara:bot-pairing",
        code: "pb_code_abc",
        botId: "muse-bot",
        displayName: "보안 확인",
        role: "보조",
        endpointUrl: "http://example.com/bot",
      }).success,
    ).toBe(false);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "urn:nara:bot-pairing",
        code: "pb_code_abc",
        botId: "muse-bot",
        displayName: "보안 확인",
        role: "보조",
        endpointUrl: "https://user:pass@example.com/bot",
      }).success,
    ).toBe(false);

    const emoji33 = "🤖".repeat(33);
    const emoji65 = "🤖".repeat(65);
    expect(
      ExternalPairedBotsListResponseSchema.safeParse({
        bots: [makeBotFixture({ displayName: emoji33 })],
      }).success,
    ).toBe(true);
    expect(
      ExternalPairedBotsListResponseSchema.safeParse({
        bots: [makeBotFixture({ displayName: emoji65 })],
      }).success,
    ).toBe(false);
    expect(
      PairExternalBotRequestSchema.safeParse({
        grantType: "urn:nara:bot-pairing",
        code: "pb_code_abc",
        botId: "emoji-bot",
        displayName: emoji33,
        role: "보조",
      }).success,
    ).toBe(true);
  });

  it("maps client safeParse errors to validation_failed and translates new server error codes", async () => {
    await expect(
      issueExternalBotPairingCode({
        allowedRoomIds: ["bad room id"],
      }),
    ).rejects.toMatchObject({
      status: 400,
      code: "validation_failed",
    });
    await expect(
      pairExternalBot({
        grantType: "urn:nara:bot-pairing",
        code: "pb_code_abc",
        botId: "system",
        displayName: "봇",
        role: "보조",
      }),
    ).rejects.toMatchObject({
      status: 400,
      code: "validation_failed",
    });
    const pkceErrorText = formatExternalBotErrorKo(
      new ConnectionsApiError(400, "pkce_invalid", "bad pkce"),
    );
    expect(pkceErrorText).toContain("연결 보안 확인 값");
    expect(pkceErrorText).not.toContain("PKCE");
    expect(
      formatExternalBotErrorKo(new ConnectionsApiError(409, "bot_revoked", "revoked")),
    ).toContain("해제된");
    expect(
      formatExternalBotErrorKo(new ConnectionsApiError(409, "bot_id_mismatch", "mismatch")),
    ).toContain("봇 ID");
    expect(
      formatExternalBotErrorKo(new ConnectionsApiError(503, "cache_full", "full")),
    ).toContain("대기 중인");
  });

  it("fails closed for missing server channels, empty connected scopes, and keeps X/LinkedIn copy consistent", async () => {
    const missingGmailDef = resolveEffectiveChannelDef(
      channelDefinitionById("gmail"),
      undefined,
      ["https://www.googleapis.com/auth/gmail.send"],
      true,
    );
    expect(missingGmailDef.canSendAfterApproval).toBe(false);
    expect(missingGmailDef.canReceive).toBe(false);
    expect(missingGmailDef.readOnlyMode).toBe(true);
    expect(missingGmailDef.supportsSync).toBe(false);

    const missingImapDef = resolveEffectiveChannelDef(
      channelDefinitionById("imap_smtp"),
      undefined,
      [],
      true,
    );
    expect(missingImapDef.supportsSync).toBe(false);

    let capabilitiesPayload = SERVER_CAPABILITIES_FIXTURE;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(capabilitiesPayload);
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [
              {
                id: "gmail-empty-scope",
                kind: "gmail",
                label: "빈 권한 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:g0",
                accountLabel: "empty@studio.kr",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "imap-omitted",
                kind: "imap_smtp",
                label: "누락 IMAP",
                transportMode: "imap_smtp",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:i0",
                accountLabel: "imap0@studio.kr",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
              {
                id: "x-empty-scope",
                kind: "x",
                label: "빈 권한 X",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:x0",
                accountLabel: "@empty",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 0,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
              },
            ],
            mcpConnectors: [],
            oauthConfiguredProviders: ["gmail", "x"],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    const view = renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());

    fireEvent.click(await screen.findByTestId("connections-channel-row-gmail-empty-scope"));
    let detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("gmail-readonly-notice")).toBeTruthy();

    fireEvent.click(screen.getByTestId("connections-channel-row-x-empty-scope"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("channel-receive-unsupported-notice").textContent).toBe(
      "게시 권한 없음 · 메시지 수신 미지원",
    );
    expect(detail.textContent).not.toContain("초안 작성");

    fireEvent.click(screen.getByTestId("connections-channel-row-threads"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(detail.textContent).toContain("승인 후 게시");
    expect(detail.textContent).not.toContain("초안 작성");
    view.unmount();

    capabilitiesPayload = {
      ...SERVER_CAPABILITIES_FIXTURE,
      channels: SERVER_CAPABILITIES_FIXTURE.channels.filter(
        (ch) => ch.id !== "gmail" && ch.id !== "imap" && ch.id !== "x" && ch.id !== "linkedin",
      ),
    };
    const omittedView = renderWithClient(<ConnectionsHub initialTab="channels" />, makeClient());

    fireEvent.click(await screen.findByTestId("connections-channel-row-gmail-empty-scope"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).queryByRole("button", { name: "동기화" })).toBeNull();

    fireEvent.click(screen.getByTestId("connections-channel-row-imap-omitted"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).queryByRole("button", { name: "동기화" })).toBeNull();

    fireEvent.click(screen.getByTestId("connections-channel-row-linkedin"));
    detail = screen.getByTestId("connections-channel-detail-panel");
    expect(within(detail).getByTestId("channel-receive-unsupported-notice").textContent).toBe(
      "메시지 수신 미지원 · 게시 기능을 쓸 수 없어요.",
    );
    expect(detail.textContent).not.toContain("승인 후 게시");
    omittedView.unmount();
  });

  it("gates advanced settings mutate and send controls when capabilities fetch fails (500)", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse({ error: { code: "internal", message: "boom" } }, 500);
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [
              {
                id: "tg-1",
                kind: "telegram",
                label: "텔레그램 운영",
                transportMode: "polling",
                state: "connected",
                hasCredentials: true,
                credentialFingerprint: "sha256:tg",
                accountLabel: "@ops",
                scopes: [],
                allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
                boundBotCount: 1,
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                updatedAt: "2026-12-29T00:00:00.000Z",
                autoReceive: true,
                pollingActive: true,
              },
            ],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({
            connectors: [
              {
                provider: "telegram",
                connectorId: "tg-1",
                configured: true,
                enabled: true,
                mode: "polling",
                webhookPath: "/api/channels/inbound/telegram",
                signatureAlgorithm: "hmac-sha256",
                signatureHeader: "x-telegram-bot-api-secret-token",
                signatureVerified: true,
                hasCredentials: true,
                credentialFingerprint: "sha256:tg",
                lastInboundAt: null,
                lastOutboundAt: null,
                lastError: null,
                pollingActive: true,
              },
            ],
            recentEvents: [],
          });
        }
        if (url.includes("/api/channels/pairings")) {
          return jsonResponse({
            pairings: [
              {
                id: "pair-1",
                provider: "telegram",
                senderId: "u1",
                displayName: "운영자",
                scopes: ["board:read"],
                allowedProjects: null,
                isOwner: true,
                createdAt: "2026-12-29T00:00:00.000Z",
                expiresAt: "2027-01-05T00:00:00.000Z",
                revokedAt: null,
              },
            ],
            pending: [],
          });
        }
        if (url.includes("/api/channels/tickets")) {
          return jsonResponse({
            tickets: [
              {
                actionId: "act-1",
                recordId: "pair-1",
                provider: "telegram",
                channelId: "chat-1",
                project: "proj-1",
                run: "run-1",
                actionKey: "key-1",
                op: "approve",
                expiresAt: "2027-01-05T00:00:00.000Z",
                consumedAt: null,
              },
            ],
          });
        }
        return jsonResponse({});
      }),
    );

    renderWithClient(
      <ConnectionsHub initialTab="channels" initialAdvancedTab="connectors" />,
      makeClient(),
    );

    expect(await screen.findByTestId("connections-capabilities-error")).toBeTruthy();
    expect(
      (await screen.findByTestId("telegram-receive-switch-tg-1") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (await screen.findByTestId("connector-configure-btn-telegram") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("connector-test-toggle-telegram") as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.click(screen.getByTestId("channels-tab-pairings"));
    expect((screen.getByTestId("pairing-request-submit") as HTMLButtonElement).disabled).toBe(true);
    expect((await screen.findByTestId("revoke-pairing-btn-pair-1") as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByTestId("channels-tab-tickets"));
    expect((await screen.findByTestId("ticket-deliver-card-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("ticket-revoke-btn") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("ticket-issue-submit") as HTMLButtonElement).disabled).toBe(true);
  });

  it("gates pairing and revoke on server capabilities, supports reconnect botId, clears expired/closed codes, and scopes revoke notice to external-bots tab", async () => {
    const capDisabledRevoke = {
      ...SERVER_CAPABILITIES_FIXTURE,
      externalBots: {
        ...SERVER_CAPABILITIES_FIXTURE.externalBots,
        pairingSupported: false,
        oneClickRevoke: false,
      },
    };
    const authExpiredBot = makeBotFixture({
      botId: "auth-expired-bot",
      displayName: "만료 봇",
      availability: { status: "auth_expired" },
      statusCode: "auth_expired",
    });
    const revokedBot = makeBotFixture({
      botId: "reconn-bot",
      displayName: "해제된 재연결 봇",
      providerId: "pickle",
      endpointUrl: "https://revoked.example.invalid/hook",
      status: "revoked",
      removed: true,
      availability: { status: "revoked" },
      statusCode: "revoked",
      revokedAtMs: Date.now() - 10_000,
    });

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(capDisabledRevoke);
        }
        if (url.endsWith("/api/external-bots")) {
          return jsonResponse({ bots: [authExpiredBot, revokedBot] });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    const lockedView = renderWithClient(
      <ConnectionsHub initialTab="external-bots" />,
      makeClient(),
    );
    expect(await screen.findByTestId("external-bots-pairing-disabled-notice")).toBeTruthy();
    expect(
      (screen.getByTestId("external-bot-open-pairing-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect((screen.getByTestId("external-bot-disconnect-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    lockedView.unmount();

    const capturedMintBodies: unknown[] = [];
    const capturedPairBodies: unknown[] = [];
    let mintCount = 0;
    let resolveRevoke: (() => void) | null = null;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse({
            ...SERVER_CAPABILITIES_FIXTURE,
            externalBots: {
              ...SERVER_CAPABILITIES_FIXTURE.externalBots,
              pairingSupported: true,
              oneClickRevoke: true,
              optInDefaultOff: false,
            },
          });
        }
        if (url.endsWith("/api/external-bots/pairing-codes") && init?.method === "POST") {
          mintCount += 1;
          capturedMintBodies.push(JSON.parse(String(init.body ?? "{}")));
          if (mintCount === 1) {
            return jsonResponse(
              {
                codeId: "code-expired-1",
                code: "pb_code_expired_value_1234",
                grantType: "urn:nara:bot-pairing",
                targetBotId: "reconn-bot",
                codeChallengeS256: null,
                allowedRoomIds: ["room-1"],
                issuedAtMs: Date.now() - 10_000,
                expiresAtMs: Date.now() - 1_000,
              },
              201,
            );
          }
          return jsonResponse(
            {
              codeId: "code-fresh-2",
              code: "pb_code_fresh_reconnect_5678",
              grantType: "urn:nara:bot-pairing",
              targetBotId: "reconn-bot",
              codeChallengeS256: null,
              allowedRoomIds: ["room-1"],
              issuedAtMs: Date.now(),
              expiresAtMs: Date.now() + 300_000,
            },
            201,
          );
        }
        if (url.endsWith("/api/external-bots/pair") && init?.method === "POST") {
          const payload = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
          capturedPairBodies.push(payload);
          return jsonResponse({
            botId: String(payload.botId),
            pairingEpoch: 2,
            tokenFamilyId: "fam-reconn",
            accessToken: "pb_at_reconn",
            accessExpiresAtMs: Date.now() + 900_000,
            refreshToken: "pb_rt_reconn",
            refreshExpiresAtMs: Date.now() + 86_400_000,
            writeMode: "read_only",
            toolPolicy: "no_tools",
            hostAccess: "no_host_access",
            securityLocks: {
              readOnly: true,
              noTools: true,
              noHostAccess: true,
              writeMode: "read_only",
              toolPolicy: "no_tools",
              hostAccess: "no_host_access",
            },
          });
        }
        if (url.endsWith("/api/external-bots/auth-expired-bot/revoke") && init?.method === "POST") {
          await new Promise<void>((resolve) => {
            resolveRevoke = resolve;
          });
          return jsonResponse({
            bot: makeBotFixture({
              ...authExpiredBot,
              status: "revoked",
              removed: true,
              availability: { status: "revoked" },
              statusCode: "revoked",
              revokedAtMs: Date.now(),
            }),
          });
        }
        if (url.endsWith("/api/external-bots")) {
          return jsonResponse({ bots: [authExpiredBot, revokedBot] });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    renderWithClient(<ConnectionsHub initialTab="external-bots" />, makeClient());
    fireEvent.click(await screen.findByTestId("external-bot-row-auth-expired-bot"));
    expect(screen.queryByTestId("external-bot-reconnect-btn")).toBeNull();
    expect(screen.getByTestId("external-bot-detail-panel").textContent).toContain("연결을 끊은 뒤");
    expect(screen.getByTestId("external-bot-disconnect-btn")).toBeTruthy();

    fireEvent.click(screen.getByTestId("external-bot-open-pairing-btn"));
    fireEvent.change(screen.getByTestId("external-bot-pair-provider-select"), {
      target: { value: "external_paired" },
    });
    fireEvent.change(screen.getByTestId("external-bot-pair-endpoint-input"), {
      target: { value: "https://other.example.invalid/old" },
    });
    fireEvent.click(screen.getByTestId("external-bot-close-pairing-btn"));

    fireEvent.click(screen.getByTestId("external-bot-row-reconn-bot"));
    fireEvent.click(screen.getByTestId("external-bot-reconnect-btn"));
    expect((screen.getByTestId("external-bot-target-id-input") as HTMLInputElement).value).toBe(
      "reconn-bot",
    );
    expect(
      (screen.getByTestId("external-bot-pair-provider-select") as HTMLSelectElement).value,
    ).toBe("pickle");
    expect(
      (screen.getByTestId("external-bot-pair-endpoint-input") as HTMLInputElement).value,
    ).toBe("https://revoked.example.invalid/hook");

    fireEvent.click(screen.getByTestId("external-bot-mint-code-btn"));
    await screen.findByTestId("external-bot-issued-code");
    expect(capturedMintBodies[0]).toMatchObject({ botId: "reconn-bot", allowedRoomIds: ["room-1"] });

    expect((screen.getByTestId("external-bot-pair-submit-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.change(screen.getByTestId("external-bot-pair-code-input"), {
      target: { value: "pb_code_fresh_replacement" },
    });
    expect((screen.getByTestId("external-bot-pair-submit-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );

    fireEvent.click(screen.getByTestId("external-bot-mint-code-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("external-bot-issued-code").textContent).toBe(
        "pb_code_fresh_reconnect_5678",
      ),
    );
    fireEvent.click(screen.getByTestId("external-bot-pair-submit-btn"));
    await waitFor(() => expect(capturedPairBodies).toHaveLength(1));
    expect(capturedPairBodies[0]).toMatchObject({
      grantType: "urn:nara:bot-pairing",
      code: "pb_code_fresh_reconnect_5678",
      botId: "reconn-bot",
      displayName: "해제된 재연결 봇",
      providerId: "pickle",
      endpointUrl: "https://revoked.example.invalid/hook",
    });

    fireEvent.click(screen.getByTestId("external-bot-row-reconn-bot"));
    fireEvent.click(screen.getByTestId("external-bot-reconnect-btn"));
    fireEvent.click(screen.getByTestId("external-bot-cancel-pairing-btn"));
    expect(screen.queryByTestId("external-bot-pairing-section")).toBeNull();
    fireEvent.click(screen.getByTestId("external-bot-open-pairing-btn"));
    expect(screen.queryByTestId("external-bot-issued-code")).toBeNull();
    expect((screen.getByTestId("external-bot-pair-code-input") as HTMLInputElement).value).toBe("");
    expect(
      (screen.getByTestId("external-bot-pair-provider-select") as HTMLSelectElement).value,
    ).toBe("muse_ai");
    expect(
      (screen.getByTestId("external-bot-pair-endpoint-input") as HTMLInputElement).value,
    ).toBe("");
    fireEvent.click(screen.getByTestId("external-bot-close-pairing-btn"));

    fireEvent.click(screen.getByTestId("external-bot-row-auth-expired-bot"));
    fireEvent.click(screen.getByTestId("external-bot-disconnect-btn"));
    fireEvent.click(screen.getByTestId("external-bot-disconnect-confirm"));
    fireEvent.click(screen.getByTestId("connections-tab-channels"));

    await act(async () => {
      resolveRevoke?.();
    });

    expect(screen.queryByTestId("connections-notice")).toBeNull();
    fireEvent.click(screen.getByTestId("connections-tab-external-bots"));
    expect(screen.queryByTestId("connections-notice")).toBeNull();
  });

  it("keeps channel error badge live on mount, gates MCP and advanced queries by active tab, and uses plain Korean transport labels", async () => {
    const errorConnectorsPayload = {
      connectors: [
        {
          id: "slack-broken",
          kind: "slack",
          label: "오류 Slack",
          transportMode: "socket_mode",
          state: "error",
          hasCredentials: true,
          credentialFingerprint: "sha256:s1",
          accountLabel: "@broken",
          scopes: [],
          allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
          boundBotCount: 0,
          lastInboundAt: null,
          lastOutboundAt: null,
          lastError: "auth_expired",
          updatedAt: "2026-12-29T00:00:00.000Z",
        },
      ],
      mcpConnectors: [],
      oauthConfiguredProviders: [],
      gate: { blocked: false, code: null, hostMode: "normal", estop: false },
    };
    const counts = {
      capabilities: 0,
      connectors: 0,
      messenger: 0,
      ingress: 0,
      pairings: 0,
      tickets: 0,
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          counts.capabilities += 1;
          return jsonResponse(SERVER_CAPABILITIES_FIXTURE);
        }
        if (url.includes("/api/channels/connectors")) {
          counts.messenger += 1;
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        if (url.includes("/api/channels/ingress")) {
          counts.ingress += 1;
          return jsonResponse({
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
          });
        }
        if (url.includes("/api/channels/pairings")) {
          counts.pairings += 1;
          return jsonResponse({ pairings: [], pending: [] });
        }
        if (url.includes("/api/channels/tickets")) {
          counts.tickets += 1;
          return jsonResponse({ tickets: [] });
        }
        if (url.includes("/api/connectors")) {
          counts.connectors += 1;
          return jsonResponse(errorConnectorsPayload);
        }
        return jsonResponse({});
      }),
    );

    const mcpClient = makeClient();
    const mcpView = renderWithClient(<ConnectionsHub initialTab="mcp" />, mcpClient);

    await waitFor(() => {
      expect(mcpClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(1);
      expect(mcpClient.mcpMarketplace.installs).toHaveBeenCalledTimes(1);
      expect(counts.capabilities).toBe(1);
      expect(counts.connectors).toBe(1);
      expect(counts.messenger).toBe(1);
      expect(screen.getByTestId("connections-tab-channels").textContent).toBe(
        "메신저·이메일 채널 1",
      );
    });
    expect(counts.ingress).toBe(0);
    expect(counts.pairings).toBe(0);
    expect(counts.tickets).toBe(0);

    fireEvent.click(screen.getByTestId("connections-refresh-btn"));
    await waitFor(() => {
      expect(mcpClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(2);
      expect(mcpClient.mcpMarketplace.installs).toHaveBeenCalledTimes(2);
      expect(counts.capabilities).toBe(2);
      expect(counts.connectors).toBe(2);
      expect(counts.messenger).toBe(2);
    });
    expect(counts.ingress).toBe(0);
    expect(counts.pairings).toBe(0);
    expect(counts.tickets).toBe(0);

    fireEvent.click(screen.getByTestId("connections-tab-channels"));
    await waitFor(() => {
      expect(counts.ingress).toBe(1);
    });
    expect(counts.pairings).toBe(0);
    expect(counts.tickets).toBe(0);
    expect(mcpClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(2);
    expect(mcpClient.mcpMarketplace.installs).toHaveBeenCalledTimes(2);

    const expectedLabels = [
      ["telegram", "주기적 수신"],
      ["slack-broken", "실시간 연결"],
      ["discord", "실시간 연결"],
      ["signed_webhook", "서명 검증"],
    ] as const;
    for (const [id, label] of expectedLabels) {
      fireEvent.click(await screen.findByTestId(`connections-channel-row-${id}`));
      const detail = screen.getByTestId("connections-channel-detail-panel");
      expect(detail.textContent).toContain(label);
      expect(detail.textContent).not.toContain("롱폴링");
      expect(detail.textContent).not.toContain("Socket Mode");
      expect(detail.textContent).not.toContain("Gateway WSS");
      expect(detail.textContent).not.toContain("HMAC-SHA256");
    }

    fireEvent.click(screen.getByTestId("channels-advanced-toggle"));
    await waitFor(() => {
      expect(counts.pairings).toBe(1);
    });
    expect(counts.tickets).toBe(0);

    fireEvent.click(screen.getByTestId("channels-tab-tickets"));
    await waitFor(() => {
      expect(counts.tickets).toBe(1);
      expect(counts.pairings).toBe(1);
    });

    fireEvent.click(screen.getByTestId("connections-refresh-btn"));
    await waitFor(() => {
      expect(counts.capabilities).toBe(3);
      expect(counts.connectors).toBe(3);
      expect(counts.messenger).toBe(3);
      expect(counts.ingress).toBe(2);
      expect(counts.pairings).toBe(2);
      expect(counts.tickets).toBe(2);
    });
    expect(mcpClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(2);
    expect(mcpClient.mcpMarketplace.installs).toHaveBeenCalledTimes(2);

    fireEvent.click(screen.getByTestId("connections-tab-mcp"));
    await waitFor(() => {
      expect(mcpClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(3);
      expect(mcpClient.mcpMarketplace.installs).toHaveBeenCalledTimes(3);
    });
    fireEvent.click(screen.getByTestId("connections-refresh-btn"));
    await waitFor(() => {
      expect(counts.capabilities).toBe(4);
      expect(counts.connectors).toBe(4);
      expect(counts.messenger).toBe(4);
      expect(mcpClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(4);
      expect(mcpClient.mcpMarketplace.installs).toHaveBeenCalledTimes(4);
    });
    expect(counts.ingress).toBe(2);
    expect(counts.pairings).toBe(2);
    expect(counts.tickets).toBe(2);
    mcpView.unmount();

    const chCounts = {
      capabilities: 0,
      connectors: 0,
      messenger: 0,
      ingress: 0,
      pairings: 0,
      tickets: 0,
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          chCounts.capabilities += 1;
          return jsonResponse(SERVER_CAPABILITIES_FIXTURE);
        }
        if (url.includes("/api/channels/connectors")) {
          chCounts.messenger += 1;
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        if (url.includes("/api/channels/ingress")) {
          chCounts.ingress += 1;
          return jsonResponse({});
        }
        if (url.includes("/api/channels/pairings")) {
          chCounts.pairings += 1;
          return jsonResponse({ pairings: [], pending: [] });
        }
        if (url.includes("/api/channels/tickets")) {
          chCounts.tickets += 1;
          return jsonResponse({ tickets: [] });
        }
        if (url.includes("/api/connectors")) {
          chCounts.connectors += 1;
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        return jsonResponse({});
      }),
    );

    const chClient = makeClient();
    const chView = renderWithClient(<ConnectionsHub initialTab="channels" />, chClient);
    await waitFor(() => {
      expect(chCounts.capabilities).toBe(1);
      expect(chCounts.connectors).toBe(1);
      expect(chCounts.messenger).toBe(1);
      expect(chCounts.ingress).toBe(1);
    });
    expect(chClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(0);
    expect(chClient.mcpMarketplace.installs).toHaveBeenCalledTimes(0);
    expect(chCounts.pairings).toBe(0);
    expect(chCounts.tickets).toBe(0);

    fireEvent.click(screen.getByTestId("connections-tab-mcp"));
    await waitFor(() => {
      expect(chClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(1);
      expect(chClient.mcpMarketplace.installs).toHaveBeenCalledTimes(1);
    });
    expect(chCounts.connectors).toBe(1);
    expect(chCounts.messenger).toBe(1);
    expect(chCounts.ingress).toBe(1);
    chView.unmount();

    const extCounts = {
      capabilities: 0,
      connectors: 0,
      messenger: 0,
      ingress: 0,
      pairings: 0,
      tickets: 0,
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          extCounts.capabilities += 1;
          return jsonResponse(SERVER_CAPABILITIES_FIXTURE);
        }
        if (url.includes("/api/external-bots")) {
          return jsonResponse({ bots: [] });
        }
        if (url.includes("/api/channels/connectors")) {
          extCounts.messenger += 1;
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        if (url.includes("/api/channels/ingress")) {
          extCounts.ingress += 1;
          return jsonResponse({});
        }
        if (url.includes("/api/channels/pairings")) {
          extCounts.pairings += 1;
          return jsonResponse({ pairings: [], pending: [] });
        }
        if (url.includes("/api/channels/tickets")) {
          extCounts.tickets += 1;
          return jsonResponse({ tickets: [] });
        }
        if (url.includes("/api/connectors")) {
          extCounts.connectors += 1;
          return jsonResponse(errorConnectorsPayload);
        }
        return jsonResponse({});
      }),
    );

    const extClient = makeClient();
    const extView = renderWithClient(<ConnectionsHub initialTab="external-bots" />, extClient);
    await waitFor(() => {
      expect(extCounts.capabilities).toBe(1);
      expect(extCounts.connectors).toBe(1);
      expect(extCounts.messenger).toBe(1);
      expect(screen.getByTestId("connections-tab-channels").textContent).toBe(
        "메신저·이메일 채널 1",
      );
    });
    expect(extClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(0);
    expect(extClient.mcpMarketplace.installs).toHaveBeenCalledTimes(0);
    expect(extCounts.ingress).toBe(0);
    expect(extCounts.pairings).toBe(0);
    expect(extCounts.tickets).toBe(0);

    fireEvent.click(screen.getByTestId("connections-tab-mcp"));
    await waitFor(() => {
      expect(extClient.mcpMarketplace.catalog).toHaveBeenCalledTimes(1);
      expect(extClient.mcpMarketplace.installs).toHaveBeenCalledTimes(1);
    });
    extView.unmount();
  });

  it("blocks archived, 401 unauthorized, 403 forbidden, 404 missing, and disconnected rooms while deduplicating rooms and aborting stale checks", async () => {
    act(() => {
      useConnectionStore.setState({ socket: "open", auth: "ok", disconnected: false });
    });

    const mapped = mapExternalPairedBotToEntry(
      makeBotFixture({
        botId: "muse-dedup",
        allowedRoomIds: ["room-dup", " room-dup ", "", "room-named"],
      }) as never,
      new Map([["room-named", "디자인 회의"]]),
    );
    expect(mapped.rooms.map((room) => [room.roomId, room.name])).toEqual([
      ["room-dup", "room-dup"],
      ["room-named", "디자인 회의"],
    ]);

    let statusCode = 200;
    let payload: unknown = { roomId: "room-arch", state: "ARCHIVED", archivedAt: 1700000002000 };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/bots/rooms")) {
          if (statusCode === 0) throw new TypeError("Failed to fetch");
          return jsonResponse(payload, statusCode);
        }
        return jsonResponse({});
      }),
    );

    expect(await checkExternalBotRoomAccess("room-arch")).toEqual({
      kind: "archived",
      message: "끝난 대화라 열 수 없어요.",
    });

    statusCode = 403;
    payload = { error: { code: "forbidden" } };
    expect((await checkExternalBotRoomAccess("room-sec")).kind).toBe("forbidden");
    expect(useConnectionStore.getState().auth).toBe("ok");

    statusCode = 404;
    payload = { error: { code: "room_not_found" } };
    expect((await checkExternalBotRoomAccess("room-gone")).kind).toBe("not_found");

    statusCode = 0;
    expect((await checkExternalBotRoomAccess("room-net")).kind).toBe("disconnected");

    statusCode = 401;
    payload = { error: { code: "sign_in_required" } };
    expect((await checkExternalBotRoomAccess("room-auth")).kind).toBe("unauthorized");
    expect(useConnectionStore.getState().auth).toBe("unauthorized");

    const namesQueryFn = externalBotRoomNamesQuery.queryFn!;
    await expect(namesQueryFn({} as never)).rejects.toMatchObject({ status: 401 });
    act(() => {
      useConnectionStore.setState({ auth: "ok", disconnected: false });
    });
    statusCode = 500;
    await expect(namesQueryFn({} as never)).rejects.toMatchObject({ status: 500 });
    statusCode = 401;
    await expect(namesQueryFn({} as never)).rejects.toMatchObject({ status: 401 });
    expect(useConnectionStore.getState().auth).toBe("unauthorized");

    act(() => {
      useConnectionStore.setState({ auth: "ok", disconnected: false });
    });

    const onOpenRoom = vi.fn();
    let resolvePending: ((value: { kind: "accessible"; roomId: string }) => void) | null = null;
    let pendingSignal: AbortSignal | undefined;
    const onCheckRoomAccess = vi.fn(
      (_roomId: string, signal?: AbortSignal) =>
        new Promise<{ kind: "accessible"; roomId: string }>((resolve) => {
          pendingSignal = signal;
          resolvePending = resolve;
        }),
    );
    const botA = {
      botId: "bot-a",
      displayName: "봇 A",
      providerLabel: "뮤즈 스튜디오",
      summary: "보조",
      status: "connected" as const,
      lastActiveLabel: null,
      rooms: [{ roomId: "room-a", name: "방 A", kind: "group" as const, active: true }],
    };
    const botB = {
      botId: "bot-b",
      displayName: "봇 B",
      providerLabel: "뮤즈 스튜디오",
      summary: "보조",
      status: "connected" as const,
      lastActiveLabel: null,
      rooms: [{ roomId: "room-b", name: "방 B", kind: "group" as const, active: true }],
    };
    const botEmpty = { ...botB, botId: "bot-empty", displayName: "빈 봇", rooms: [] };
    const caps = {
      pairingSupported: true,
      optInDefaultOff: false,
      fixedSecurityLocks: ["read_only", "no_tools", "no_host_access"] as (
        | "read_only"
        | "no_tools"
        | "no_host_access"
      )[],
      oneClickRevoke: true,
      catalog: [{ id: "muse_ai", status: "available" as const }],
    };

    const view = render(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botB]}
        loadState="ok"
        capabilities={caps}
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );

    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    expect((screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("external-bot-disconnect-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );

    fireEvent.click(screen.getByTestId("external-bot-disconnect-btn"));
    expect(pendingSignal?.aborted).toBe(true);
    await act(async () => {
      resolvePending?.({ kind: "accessible", roomId: "room-a" });
    });
    expect(onOpenRoom).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "취소" }));

    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botB]}
        loadState="ok"
        capabilities={caps}
        serverDisconnected
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );
    expect(pendingSignal?.aborted).toBe(true);
    await act(async () => {
      resolvePending?.({ kind: "accessible", roomId: "room-a" });
    });
    expect(onOpenRoom).not.toHaveBeenCalled();
    expect(screen.getByTestId("external-bot-open-room-reason").textContent).toContain(
      "서버 연결이 끊겨",
    );

    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botB]}
        loadState="ok"
        capabilities={caps}
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );
    expect((screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );
    expect(screen.getByTestId("external-bot-open-room-btn").textContent).toBe("대화 열기");
    expect((screen.getByTestId("external-bot-disconnect-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );

    const onCheckUnauthorized = vi.fn(async () => ({
      kind: "unauthorized" as const,
      message: "다시 로그인한 뒤 대화를 열 수 있어요.",
    }));
    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botB]}
        loadState="ok"
        capabilities={caps}
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckUnauthorized}
        onOpenRoom={onOpenRoom}
      />,
    );
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    expect((await screen.findByTestId("external-bot-open-room-error")).textContent).toContain(
      "다시 로그인",
    );
    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botB]}
        loadState="ok"
        capabilities={caps}
        roomAuthRequired
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckUnauthorized}
        onOpenRoom={onOpenRoom}
      />,
    );
    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botB]}
        loadState="ok"
        capabilities={caps}
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckUnauthorized}
        onOpenRoom={onOpenRoom}
      />,
    );
    expect(screen.queryByTestId("external-bot-open-room-error")).toBeNull();
    expect((screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );

    const botDupNames = {
      ...botA,
      rooms: [
        { roomId: "room-same-1", name: "디자인 회의", kind: "group" as const, active: true },
        { roomId: "room-same-2", name: "디자인 회의", kind: "group" as const, active: true },
      ],
    };
    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botDupNames]}
        loadState="ok"
        capabilities={caps}
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );
    const sameBtn1 = screen.getByTestId("external-bot-room-option-room-same-1");
    const sameBtn2 = screen.getByTestId("external-bot-room-option-room-same-2");
    expect(sameBtn1.textContent).toContain("room-same-1");
    expect(sameBtn1.getAttribute("aria-label")).toContain("room-same-1");
    expect(sameBtn2.textContent).toContain("room-same-2");
    expect(sameBtn2.getAttribute("aria-label")).toContain("room-same-2");

    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botEmpty]}
        loadState="ok"
        capabilities={caps}
        onDisconnectBot={vi.fn()}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );
    expect(screen.getByTestId("external-bot-open-room-reason").textContent).toContain(
      "연결된 대화가 없어",
    );
    view.unmount();
  });

  it("redirects /channels to settings, navigates to /bots?room= with zero writes, and supports ChannelsPage open room", async () => {
    act(() => {
      useConnectionStore.setState({ socket: "open", auth: "ok", disconnected: false });
    });
    const requests: Array<{ method: string; url: string }> = [];
    const bot = makeBotFixture({
      botId: "muse-nav",
      displayName: "뮤즈봇",
      allowedRoomIds: ["room-secret", "room-design", "room-design"],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        requests.push({ method: (init?.method ?? "GET").toUpperCase(), url });
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(SERVER_CAPABILITIES_FIXTURE);
        }
        if (url.endsWith("/api/external-bots")) {
          return jsonResponse({ bots: [bot] });
        }
        if (url.endsWith("/api/bots/rooms/room-secret")) {
          return jsonResponse({ error: { code: "forbidden" } }, 403);
        }
        if (url.endsWith("/api/bots/rooms/room-design")) {
          return jsonResponse({ roomId: "room-design", name: "디자인방", state: "IDLE" });
        }
        if (url.endsWith("/api/bots/rooms")) {
          return jsonResponse({
            rooms: [{ roomId: "room-design", name: "디자인방", state: "IDLE" }],
          });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        return jsonResponse({});
      }),
    );

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createAppRouter(createMemoryHistory({ initialEntries: ["/channels"] }));
    const appView = render(
      <ClientProvider client={makeClient()}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/settings/connections");
      expect(router.state.location.search).toEqual({ tab: "channels" });
    });
    fireEvent.click(await screen.findByTestId("connections-tab-external-bots"));
    const designOptions = await screen.findAllByTestId("external-bot-room-option-room-design");
    expect(designOptions).toHaveLength(1);
    expect(designOptions[0]?.textContent).toContain("디자인방");

    fireEvent.click(screen.getByTestId("external-bot-room-option-room-secret"));
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    expect((await screen.findByTestId("external-bot-open-room-error")).textContent).toContain(
      "권한",
    );
    expect(router.state.location.pathname).toBe("/settings/connections");

    fireEvent.click(designOptions[0]!);
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/bots");
      expect(router.state.location.search).toEqual({ room: "room-design" });
    });
    await waitFor(() => expect(screen.queryByTestId("settings-shell")).toBeNull());
    expect(requests.filter((r) => r.method !== "GET")).toEqual([]);
    appView.unmount();

    const root = createRootRoute();
    const channelsRoute = createRoute({
      getParentRoute: () => root,
      path: "/channels",
      component: () => <ChannelsPage />,
    });
    const botsRoute = createRoute({
      getParentRoute: () => root,
      path: "/bots",
      validateSearch: (s: Record<string, unknown>): { room?: string } =>
        typeof s.room === "string" ? { room: s.room } : {},
      component: () => <div data-testid="channels-opened-bots" />,
    });
    const chRouter = createRouter({
      routeTree: root.addChildren([channelsRoute, botsRoute]),
      history: createMemoryHistory({ initialEntries: ["/channels"] }),
    });
    const chQueryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <ClientProvider client={makeClient()}>
        <QueryClientProvider client={chQueryClient}>
          <TooltipProvider>
            <RouterProvider router={chRouter} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    fireEvent.click(await screen.findByTestId("connections-tab-external-bots"));
    fireEvent.click(await screen.findByTestId("external-bot-room-option-room-design"));
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    expect(await screen.findByTestId("channels-opened-bots")).toBeTruthy();
    expect(chRouter.state.location.pathname).toBe("/bots");
    expect(chRouter.state.location.search).toEqual({ room: "room-design" });
  });

  it("aborts in-flight room checks when minting or pairing starts so late responses never navigate or hide issued codes", async () => {
    const botA = {
      botId: "bot-a",
      displayName: "봇 A",
      providerLabel: "뮤즈 스튜디오",
      summary: "보조",
      status: "connected" as const,
      lastActiveLabel: null,
      rooms: [{ roomId: "room-a", name: "방 A", kind: "group" as const, active: true }],
    };
    const caps = {
      pairingSupported: true,
      optInDefaultOff: false,
      fixedSecurityLocks: ["read_only", "no_tools", "no_host_access"] as (
        | "read_only"
        | "no_tools"
        | "no_host_access"
      )[],
      oneClickRevoke: true,
      catalog: [{ id: "muse_ai", status: "available" as const }],
    };
    const onOpenRoom = vi.fn();
    const pendingRooms: Array<{
      signal: AbortSignal | undefined;
      resolve: (value: { kind: "accessible"; roomId: string }) => void;
      reject: (reason?: unknown) => void;
    }> = [];
    const onCheckRoomAccess = vi.fn(
      (_roomId: string, signal?: AbortSignal) =>
        new Promise<{ kind: "accessible"; roomId: string }>((resolve, reject) => {
          pendingRooms.push({ signal, resolve, reject });
        }),
    );
    let resolveMint:
      | ((value: {
          codeId: string;
          code: string;
          grantType: "urn:nara:bot-pairing";
          targetBotId: string | null;
          codeChallengeS256: string | null;
          allowedRoomIds: string[];
          issuedAtMs: number;
          expiresAtMs: number;
        }) => void)
      | null = null;
    let rejectMint: ((reason?: unknown) => void) | null = null;
    const onIssuePairingCode = vi.fn(
      () =>
        new Promise<{
          codeId: string;
          code: string;
          grantType: "urn:nara:bot-pairing";
          targetBotId: string | null;
          codeChallengeS256: string | null;
          allowedRoomIds: string[];
          issuedAtMs: number;
          expiresAtMs: number;
        }>((resolve, reject) => {
          resolveMint = resolve;
          rejectMint = reject;
        }),
    );
    let resolvePair:
      | ((value: {
          botId: string;
          pairingEpoch: number;
          accessExpiresAtMs: number;
          refreshExpiresAtMs: number;
          writeMode: "read_only";
          toolPolicy: "no_tools";
          hostAccess: "no_host_access";
          securityLocks: {
            readOnly: true;
            noTools: true;
            noHostAccess: true;
            writeMode: "read_only";
            toolPolicy: "no_tools";
            hostAccess: "no_host_access";
          };
        }) => void)
      | null = null;
    let rejectPair: ((reason?: unknown) => void) | null = null;
    const onPairBot = vi.fn(
      () =>
        new Promise<{
          botId: string;
          pairingEpoch: number;
          accessExpiresAtMs: number;
          refreshExpiresAtMs: number;
          writeMode: "read_only";
          toolPolicy: "no_tools";
          hostAccess: "no_host_access";
          securityLocks: {
            readOnly: true;
            noTools: true;
            noHostAccess: true;
            writeMode: "read_only";
            toolPolicy: "no_tools";
            hostAccess: "no_host_access";
          };
        }>((resolve, reject) => {
          resolvePair = resolve;
          rejectPair = reject;
        }),
    );
    const botPaired = { ...botA, botId: "bot-new", displayName: "새 봇" };
    const view = render(
      <ExternalBotsTab
        search=""
        pairedBots={[botA]}
        loadState="ok"
        capabilities={caps}
        onIssuePairingCode={onIssuePairingCode}
        onPairBot={onPairBot}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );

    fireEvent.click(screen.getByTestId("external-bot-open-pairing-btn"));
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    expect(pendingRooms).toHaveLength(1);
    expect(pendingRooms[0]?.signal?.aborted).toBe(false);

    fireEvent.click(screen.getByTestId("external-bot-mint-code-btn"));
    expect(pendingRooms[0]?.signal?.aborted).toBe(true);
    await act(async () => {
      resolveMint?.({
        codeId: "test-code-id-1",
        code: "test-only-dummy-code-1",
        grantType: "urn:nara:bot-pairing",
        targetBotId: null,
        codeChallengeS256: null,
        allowedRoomIds: ["room-a"],
        issuedAtMs: Date.now(),
        expiresAtMs: Date.now() + 300_000,
      });
    });
    await act(async () => {
      pendingRooms[0]?.resolve({ kind: "accessible", roomId: "room-a" });
    });
    expect(onOpenRoom).not.toHaveBeenCalled();
    expect(screen.getByTestId("external-bot-issued-code").textContent).toBe(
      "test-only-dummy-code-1",
    );
    const openBtn = screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement;
    expect(openBtn.disabled).toBe(false);
    expect(openBtn.textContent).toBe("대화 열기");

    fireEvent.click(openBtn);
    expect(pendingRooms).toHaveLength(2);
    fireEvent.click(screen.getByTestId("external-bot-pair-submit-btn"));
    expect(pendingRooms[1]?.signal?.aborted).toBe(true);
    await act(async () => {
      pendingRooms[1]?.resolve({ kind: "accessible", roomId: "room-a" });
    });
    expect(onOpenRoom).not.toHaveBeenCalled();
    expect(screen.getByTestId("external-bot-pairing-error").textContent).toContain("모두 입력");
    expect(screen.getByTestId("external-bot-issued-code").textContent).toBe(
      "test-only-dummy-code-1",
    );

    fireEvent.change(screen.getByTestId("external-bot-pair-id-input"), {
      target: { value: "bot-new" },
    });
    fireEvent.change(screen.getByTestId("external-bot-pair-name-input"), {
      target: { value: "새 봇" },
    });
    fireEvent.change(screen.getByTestId("external-bot-pair-role-input"), {
      target: { value: "보조" },
    });
    fireEvent.click(openBtn);
    expect(pendingRooms).toHaveLength(3);
    fireEvent.click(screen.getByTestId("external-bot-pair-submit-btn"));
    expect(pendingRooms[2]?.signal?.aborted).toBe(true);
    await act(async () => {
      pendingRooms[2]?.resolve({ kind: "accessible", roomId: "room-a" });
    });
    expect(onOpenRoom).not.toHaveBeenCalled();
    expect(screen.getByTestId("external-bot-issued-code").textContent).toBe(
      "test-only-dummy-code-1",
    );

    await act(async () => {
      rejectPair?.(new ConnectionsApiError(500, "internal", "boom"));
    });
    expect(screen.getByTestId("external-bot-pairing-error")).toBeTruthy();
    expect(screen.getByTestId("external-bot-issued-code").textContent).toBe(
      "test-only-dummy-code-1",
    );
    expect((screen.getByTestId("external-bot-pair-submit-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );
    expect(openBtn.disabled).toBe(false);

    fireEvent.click(openBtn);
    expect(pendingRooms).toHaveLength(4);
    fireEvent.click(screen.getByTestId("external-bot-mint-code-btn"));
    expect(pendingRooms[3]?.signal?.aborted).toBe(true);
    await act(async () => {
      rejectMint?.(new ConnectionsApiError(503, "unavailable", "down"));
    });
    await act(async () => {
      pendingRooms[3]?.reject(new TypeError("network failed"));
    });
    expect(screen.queryByTestId("external-bot-open-room-error")).toBeNull();
    expect(screen.getByTestId("external-bot-pairing-error")).toBeTruthy();
    expect((screen.getByTestId("external-bot-mint-code-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );
    expect(openBtn.disabled).toBe(false);

    fireEvent.click(screen.getByTestId("external-bot-mint-code-btn"));
    await act(async () => {
      resolveMint?.({
        codeId: "test-code-id-2",
        code: "test-only-dummy-code-2",
        grantType: "urn:nara:bot-pairing",
        targetBotId: null,
        codeChallengeS256: null,
        allowedRoomIds: ["room-a"],
        issuedAtMs: Date.now(),
        expiresAtMs: Date.now() + 300_000,
      });
    });
    expect(screen.getByTestId("external-bot-issued-code").textContent).toBe(
      "test-only-dummy-code-2",
    );

    fireEvent.click(openBtn);
    expect(pendingRooms).toHaveLength(5);
    await act(async () => {
      pendingRooms[4]?.reject(new TypeError("network failed"));
    });
    expect(screen.getByTestId("external-bot-open-room-error")).toBeTruthy();
    expect(openBtn.disabled).toBe(false);

    fireEvent.click(openBtn);
    expect(pendingRooms).toHaveLength(6);
    fireEvent.click(screen.getByTestId("external-bot-pair-submit-btn"));
    expect(pendingRooms[5]?.signal?.aborted).toBe(true);
    view.rerender(
      <ExternalBotsTab
        search=""
        pairedBots={[botA, botPaired]}
        loadState="ok"
        capabilities={caps}
        onIssuePairingCode={onIssuePairingCode}
        onPairBot={onPairBot}
        onCheckRoomAccess={onCheckRoomAccess}
        onOpenRoom={onOpenRoom}
      />,
    );
    await act(async () => {
      resolvePair?.({
        botId: "bot-new",
        pairingEpoch: 1,
        accessExpiresAtMs: Date.now() + 900_000,
        refreshExpiresAtMs: Date.now() + 86_400_000,
        writeMode: "read_only",
        toolPolicy: "no_tools",
        hostAccess: "no_host_access",
        securityLocks: {
          readOnly: true,
          noTools: true,
          noHostAccess: true,
          writeMode: "read_only",
          toolPolicy: "no_tools",
          hostAccess: "no_host_access",
        },
      });
    });
    await act(async () => {
      pendingRooms[5]?.resolve({ kind: "accessible", roomId: "room-a" });
    });
    expect(onOpenRoom).not.toHaveBeenCalled();
    expect(screen.queryByTestId("external-bot-pairing-section")).toBeNull();
    expect(screen.getByTestId("external-bot-detail-panel").getAttribute("aria-label")).toBe(
      "새 봇",
    );
    view.unmount();
  });
});
