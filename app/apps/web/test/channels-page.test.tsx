import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  ChannelActionTicket,
  ChannelConnectorEvent,
  MessengerAdapterStatus,
  PairedChannelRecord,
  PendingPairingRequest,
} from "@/components/channels/channels-api";
import { ChannelsPage } from "@/routes/channels";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeInitialState() {
  const connectors: MessengerAdapterStatus[] = [
    {
      provider: "telegram",
      connectorId: null,
      configured: false,
      enabled: false,
      mode: "webhook",
      webhookPath: "/api/channels/connectors/telegram/webhook",
      signatureAlgorithm: "X-Telegram-Bot-Api-Secret-Token (timingSafeEqual)",
      signatureHeader: "x-telegram-bot-api-secret-token",
      signatureVerified: false,
      hasCredentials: false,
      credentialFingerprint: null,
      lastInboundAt: null,
      lastOutboundAt: null,
      lastError: null,
      pollingActive: false,
    },
    {
      provider: "slack",
      connectorId: "slack",
      configured: true,
      enabled: true,
      mode: "webhook",
      webhookPath: "/api/channels/connectors/slack/webhook",
      signatureAlgorithm: "HMAC-SHA256 v0 (timestamp + rawBody)",
      signatureHeader: "x-slack-signature",
      signatureVerified: true,
      hasCredentials: true,
      credentialFingerprint: "sha256:a1b2c3d4",
      lastInboundAt: "2026-11-25T10:00:00.000Z",
      lastOutboundAt: "2026-11-25T10:01:00.000Z",
      lastError: null,
      pollingActive: false,
    },
    {
      provider: "discord",
      connectorId: null,
      configured: false,
      enabled: false,
      mode: "webhook",
      webhookPath: "/api/channels/connectors/discord/webhook",
      signatureAlgorithm: "Ed25519 (timestamp + rawBody)",
      signatureHeader: "x-signature-ed25519",
      signatureVerified: false,
      hasCredentials: false,
      credentialFingerprint: null,
      lastInboundAt: null,
      lastOutboundAt: null,
      lastError: null,
      pollingActive: false,
    },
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
  ];

  const pairings: PairedChannelRecord[] = [
    {
      id: "pair-rec-1",
      provider: "slack",
      senderId: "U_OPS_1",
      displayName: "Ops Slack",
      provenance: "channel:slack",
      scopes: ["board:read", "action:approve"],
      allowedProjects: ["proj-core"],
      createdAt: "2026-11-25T09:00:00.000Z",
      expiresAt: "2026-12-25T09:00:00.000Z",
      revokedAt: null,
    },
  ];

  const pending: PendingPairingRequest[] = [];

  const tickets: ChannelActionTicket[] = [
    {
      actionId: "act_existing1234",
      recordId: "pair-rec-1",
      provider: "slack",
      channelId: "C_OPS",
      project: "proj-core",
      run: "run-101",
      actionKey: "ak-deploy-1",
      op: "approve",
      createdAt: "2026-11-25T10:00:00.000Z",
      expiresAt: "2026-11-25T10:10:00.000Z",
      consumedAt: null,
    },
  ];

  const recentEvents: ChannelConnectorEvent[] = [
    {
      id: "evt_1",
      provider: "slack",
      direction: "inbound",
      outcome: "ok",
      detail: "Inbound event_callback",
      at: "2026-11-25T10:00:00.000Z",
    },
  ];

  return { connectors, pairings, pending, tickets, recentEvents };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

afterEach(() => {
  useLocaleStore.getState().setLanguage("en");
  vi.restoreAllMocks();
});

describe("ChannelsPage Web UI", () => {
  it("renders all 4 provider cards, configures Telegram, runs dry-run test, manages pairings, inspects/delivers ActionTickets, and simulates inbound commands", async () => {
    const state = makeInitialState();
    const fetchMock = vi.fn(async (rawUrl: string | URL | Request, init?: RequestInit) => {
      const url =
        typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
      const method = (init?.method ?? "GET").toUpperCase();
      const parsedBody =
        typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};

      if (url.endsWith("/api/connectors") && method === "GET") {
        return jsonResponse({
          connectors: [],
          gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          mcpConnectors: [],
          oauthConfiguredProviders: [],
        });
      }
      if (url.endsWith("/api/channels/connectors") && method === "GET") {
        return jsonResponse({ connectors: state.connectors, recentEvents: state.recentEvents });
      }
      if (url.endsWith("/api/channels/connectors/telegram") && method === "PUT") {
        const tg = state.connectors.find((c) => c.provider === "telegram");
        if (tg) {
          Object.assign(tg, {
            connectorId: "telegram",
            configured: true,
            enabled: true,
            hasCredentials: true,
            credentialFingerprint: "sha256:99887766",
          });
        }
        return jsonResponse({ connector: tg });
      }
      if (url.endsWith("/api/channels/connectors/telegram/test") && method === "POST") {
        return jsonResponse({
          ok: true,
          dryRun: true,
          provider: "telegram",
          formattedPayload: { chat_id: parsedBody.channelId, text: "AgentFlow Connectivity Check" },
        });
      }
      if (url.endsWith("/api/channels/connectors/slack/send") && method === "POST") {
        return jsonResponse({
          delivery: {
            ok: true,
            provider: "slack",
            channelId: "C_OPS",
            externalMessageId: "1732528800.1",
            status: 200,
            deliveredAt: "2026-11-25T10:02:00.000Z",
          },
        });
      }
      if (url.endsWith("/api/channels/pairings") && method === "GET") {
        return jsonResponse({ pairings: state.pairings, pending: state.pending });
      }
      if (url.endsWith("/api/channels/pairings/request") && method === "POST") {
        const nextPending: PendingPairingRequest = {
          pairingId: "pair_pending_1",
          provider: parsedBody.provider as PendingPairingRequest["provider"],
          senderId: String(parsedBody.senderId),
          displayName: String(parsedBody.displayName),
          requestedScopes: parsedBody.requestedScopes as PendingPairingRequest["requestedScopes"],
          createdAt: "2026-11-25T10:03:00.000Z",
          expiresAt: "2026-11-25T10:08:00.000Z",
        };
        state.pending.push(nextPending);
        return jsonResponse({ pending: nextPending, confirmationCode: "ABCD2345" }, 201);
      }
      if (url.endsWith("/api/channels/pairings/confirm") && method === "POST") {
        state.pending.length = 0;
        const record: PairedChannelRecord = {
          id: "pair-rec-2",
          provider: "telegram",
          senderId: "tg_user_99",
          displayName: "Mobile Ops",
          provenance: "channel:telegram",
          scopes: ["board:read"],
          isOwner: parsedBody.isOwner === true,
          createdAt: "2026-11-25T10:04:00.000Z",
          expiresAt: "2026-12-25T10:04:00.000Z",
          revokedAt: null,
        };
        state.pairings.push(record);
        return jsonResponse({ token: "cdc_test_issued_token_once", record }, 201);
      }
      if (url.includes("/api/channels/pairings/pair-rec-1") && method === "DELETE") {
        const rec = state.pairings.find((p) => p.id === "pair-rec-1");
        if (rec) {
          Object.assign(rec, { revokedAt: "2026-11-25T10:05:00.000Z" });
        }
        return jsonResponse({ ok: true });
      }
      if (url.endsWith("/api/channels/tickets") && method === "GET") {
        return jsonResponse({ tickets: state.tickets });
      }
      if (url.includes("/api/channels/tickets/act_existing1234") && method === "DELETE") {
        state.tickets.length = 0;
        return jsonResponse({ ok: true });
      }
      if (url.endsWith("/api/channels/inbound/test") && method === "POST") {
        return jsonResponse({
          taggedMessage: {
            source: "channel:slack",
            provider: "slack",
            senderId: String(parsedBody.senderId),
            channelId: String(parsedBody.channelId),
            messageId: "sim_1234",
            untrusted: true,
            canAuthorizeOwnerTrustWords: false,
            canUnlockLocalFiles: false,
            canUnlockComputerUse: false,
            rawText: String(parsedBody.text),
            receivedAt: "2026-11-25T10:06:00.000Z",
          },
          parsedCommand: { kind: "board_status", requiredScope: "board:read" },
          senderPaired: true,
          pairedRecord: state.pairings[0] ?? null,
          wouldAllow: true,
        });
      }
      return jsonResponse({ error: { message: `Unhandled ${method} ${url}` } }, 404);
    });

    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<ChannelsPage />, undefined, { withRouter: true });

    fireEvent.click(await screen.findByTestId("channels-advanced-toggle"));
    fireEvent.click(screen.getByTestId("channels-tab-connectors"));
    expect(await screen.findByTestId("connector-card-telegram")).toBeTruthy();
    expect(screen.getByTestId("connector-card-slack")).toBeTruthy();
    expect(screen.getByTestId("connector-card-discord")).toBeTruthy();
    expect(screen.getByTestId("connector-card-whatsapp")).toBeTruthy();
    expect(screen.getByTestId("connector-sig-status-slack").textContent).toContain(
      "Signature verified",
    );

    fireEvent.click(screen.getByTestId("connector-configure-btn-telegram"));
    fireEvent.change(screen.getByTestId("telegram-bot-token-input"), {
      target: { value: "123456789:AABBccDDeeFFggHHiiJJkkLLmmNNooPPqqRR" },
    });
    fireEvent.change(screen.getByTestId("telegram-webhook-secret-input"), {
      target: { value: "tg_webhook_secret_token_32_bytes_ok" },
    });
    fireEvent.click(screen.getByTestId("connector-save-btn-telegram"));

    await waitFor(() =>
      expect(screen.getByTestId("connector-status-telegram").textContent).toContain("Connected"),
    );

    fireEvent.click(screen.getByTestId("connector-test-toggle-telegram"));
    expect(screen.queryByTestId("connector-sendtest-btn-telegram")).toBeNull();
    expect(screen.getByTestId("connector-sendtest-note-telegram")).toBeTruthy();
    fireEvent.change(screen.getByTestId("connector-test-channel-telegram"), {
      target: { value: "tg_-100999" },
    });
    fireEvent.click(screen.getByTestId("connector-dryrun-btn-telegram"));
    expect((await screen.findByTestId("connector-test-output-telegram")).textContent).toContain(
      "AgentFlow Connectivity Check",
    );

    fireEvent.click(screen.getByTestId("channels-tab-pairings"));
    expect(await screen.findByTestId("paired-record-pair-rec-1")).toBeTruthy();

    fireEvent.change(screen.getByTestId("pairing-sender-input"), {
      target: { value: "tg_user_99" },
    });
    fireEvent.change(screen.getByTestId("pairing-display-name-input"), {
      target: { value: "Mobile Ops" },
    });
    fireEvent.click(screen.getByTestId("pairing-request-submit"));
    expect(await screen.findByTestId("pending-pairing-pair_pending_1")).toBeTruthy();
    expect(screen.getByTestId("pairing-confirmation-code-banner")).toBeTruthy();
    expect(screen.getByTestId("pairing-confirmation-code-value-pair_pending_1").textContent).toBe(
      "ABCD2345",
    );

    fireEvent.change(screen.getByTestId("confirm-code-input-pair_pending_1"), {
      target: { value: "ABCD2345" },
    });
    const confirmOwnerToggle = screen.getByTestId(
      "confirm-owner-toggle-pair_pending_1",
    ) as HTMLInputElement;
    expect(confirmOwnerToggle.checked).toBe(false);
    fireEvent.click(confirmOwnerToggle);
    expect(confirmOwnerToggle.checked).toBe(true);
    fireEvent.click(screen.getByTestId("confirm-pairing-btn-pair_pending_1"));
    expect((await screen.findByTestId("pairing-issued-token-value")).textContent).toBe(
      "cdc_test_issued_token_once",
    );
    expect(screen.queryByTestId("pairing-confirmation-code-banner")).toBeNull();
    const confirmCall = fetchMock.mock.calls.find(
      ([reqUrl, reqInit]) =>
        String(reqUrl).endsWith("/api/channels/pairings/confirm") && reqInit?.method === "POST",
    );
    expect(JSON.parse(String(confirmCall?.[1]?.body ?? "{}"))).toMatchObject({
      pairingId: "pair_pending_1",
      confirmationCode: "ABCD2345",
      confirmedHuman: true,
      isOwner: true,
    });
    useLocaleStore.getState().setLanguage("en");
    expect(screen.getByTestId("paired-record-pair-rec-2").textContent).toContain("Owner");

    fireEvent.click(screen.getByTestId("revoke-pairing-btn-pair-rec-1"));
    await waitFor(() =>
      expect(screen.getByTestId("paired-record-pair-rec-1").textContent).toContain("Revoked"),
    );

    fireEvent.click(screen.getByTestId("channels-tab-tickets"));
    expect((await screen.findByTestId("ticket-detail-command")).textContent).toBe(
      "/approve act_existing1234",
    );
    fireEvent.click(screen.getByTestId("ticket-deliver-card-btn"));
    expect((await screen.findByTestId("tickets-notice-banner")).textContent).toContain(
      "Delivered card for act_existing1234",
    );
    fireEvent.click(screen.getByTestId("ticket-revoke-btn"));
    expect(await screen.findByTestId("tickets-empty")).toBeTruthy();

    fireEvent.click(screen.getByTestId("channels-tab-inbound"));
    expect(await screen.findByTestId("webhook-status-row-whatsapp")).toBeTruthy();
    expect(screen.getByTestId("connector-event-evt_1")).toBeTruthy();
    const run = screen.getByTestId("inbound-test-run-btn");
    expect(run.hasAttribute("disabled")).toBe(true);
    fireEvent.change(screen.getByTestId("inbound-test-provider"), { target: { value: "slack" } });
    fireEvent.change(screen.getByTestId("inbound-test-text"), { target: { value: "/board" } });
    const before = fetchMock.mock.calls.length;
    fireEvent.click(screen.getByTestId("inbound-preview"));
    expect(screen.getByTestId("inbound-preview-text").textContent).toBe("/board");
    expect(fetchMock.mock.calls).toHaveLength(before);
    fireEvent.click(run);
    expect((await screen.findByTestId("inbound-test-verdict")).textContent).toMatch(
      /^(Would Allow|허용)$/,
    );
    fireEvent.change(screen.getByTestId("inbound-test-sender"), {
      target: { value: "another-sender" },
    });
    expect(screen.queryByTestId("inbound-test-verdict")).toBeNull();
  });

  it("scopes card reconfigure and disconnect actions to the displayed connectorId and surfaces 409 conflicts", async () => {
    const putCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    const deleteUrls: string[] = [];
    let activeSlackId: string | null = "slack-team-ops";
    let rejectNextDelete = false;

    const makeSlack = (connectorId: string | null): MessengerAdapterStatus => ({
      provider: "slack",
      connectorId,
      configured: connectorId !== null,
      enabled: connectorId !== null,
      mode: "webhook",
      webhookPath: "/api/channels/connectors/slack/webhook",
      signatureAlgorithm: "HMAC-SHA256 (timestamp + rawBody)",
      signatureHeader: "x-agentflow-signature",
      signatureVerified: false,
      hasCredentials: connectorId !== null,
      credentialFingerprint: connectorId ? `fp:${connectorId}` : null,
      lastInboundAt: null,
      lastOutboundAt: null,
      lastError: null,
      pollingActive: false,
    });

    const fetchMock = vi.fn(async (rawUrl: string | URL | Request, init?: RequestInit) => {
      const url =
        typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
      const method = (init?.method ?? "GET").toUpperCase();
      const body =
        typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};

      if (url.endsWith("/api/connectors") && method === "GET") {
        return jsonResponse({
          connectors: [],
          gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          mcpConnectors: [],
          oauthConfiguredProviders: [],
        });
      }
      if (url.endsWith("/api/channels/connectors") && method === "GET") {
        return jsonResponse({ connectors: [makeSlack(activeSlackId)], recentEvents: [] });
      }
      if (url.endsWith("/api/channels/connectors/slack") && method === "PUT") {
        putCalls.push({ url, body });
        return jsonResponse({ connector: makeSlack(activeSlackId) });
      }
      if (url.includes("/api/channels/connectors/slack") && method === "DELETE") {
        deleteUrls.push(url);
        if (rejectNextDelete) {
          return jsonResponse(
            {
              error: {
                code: "connector_target_mismatch",
                message: "Requested connectorId does not match currently selected slack connector",
              },
            },
            409,
          );
        }
        activeSlackId = "slack-sibling";
        return jsonResponse({ ok: true, connector: makeSlack(activeSlackId) });
      }
      if (url.endsWith("/api/channels/pairings") && method === "GET") {
        return jsonResponse({ pairings: [], pending: [] });
      }
      if (url.endsWith("/api/channels/tickets") && method === "GET") {
        return jsonResponse({ tickets: [] });
      }
      return jsonResponse({ error: { message: `Unhandled ${method} ${url}` } }, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<ChannelsPage />, undefined, { withRouter: true });

    fireEvent.click(await screen.findByTestId("channels-advanced-toggle"));
    fireEvent.click(screen.getByTestId("channels-tab-connectors"));
    expect(await screen.findByTestId("connector-card-slack")).toBeTruthy();

    fireEvent.click(screen.getByTestId("connector-configure-btn-slack"));
    fireEvent.change(screen.getByTestId("slack-bot-token-input"), {
      target: { value: "xoxb-scoped-reconf" },
    });
    fireEvent.click(screen.getByTestId("connector-save-btn-slack"));

    await waitFor(() => {
      expect(putCalls).toHaveLength(1);
    });
    expect(putCalls[0]?.body.connectorId).toBe("slack-team-ops");
    expect(putCalls[0]?.body.botToken).toBe("xoxb-scoped-reconf");

    const firstDisconnectBtn = screen.getByTestId(
      "connector-disconnect-btn-slack",
    ) as HTMLButtonElement;
    await waitFor(() => expect(firstDisconnectBtn.disabled).toBe(false));
    fireEvent.click(firstDisconnectBtn);
    expect(screen.getByTestId("connector-disconnect-target").textContent).toContain(
      "slack-team-ops",
    );
    fireEvent.click(screen.getByTestId("connector-disconnect-cancel"));
    expect(deleteUrls).toHaveLength(0);
    fireEvent.click(screen.getByTestId("connector-disconnect-btn-slack"));
    fireEvent.click(await screen.findByTestId("connector-disconnect-confirm"));

    await waitFor(() => {
      expect(deleteUrls).toHaveLength(1);
    });
    expect(deleteUrls[0]).toContain("/api/channels/connectors/slack?connectorId=slack-team-ops");

    rejectNextDelete = true;
    await waitFor(() => {
      expect(screen.getByTestId("connector-card-slack").textContent).toContain("fp:slack-sibling");
    });
    fireEvent.click(screen.getByTestId("connector-disconnect-btn-slack"));
    fireEvent.click(await screen.findByTestId("connector-disconnect-confirm"));

    await waitFor(() => {
      expect(deleteUrls).toHaveLength(2);
      expect(screen.getByTestId("connector-error-banner").textContent).toContain(
        "does not match currently selected slack connector",
      );
    });
    expect(deleteUrls[1]).toContain("/api/channels/connectors/slack?connectorId=slack-sibling");
  });

  it("ignores slower stale reload responses when a newer reload finishes first", async () => {
    let connectorsCall = 0;
    let firstAborted = false;
    let resolveFirst!: (res: Response) => void;
    const firstPromise = new Promise<Response>((resolve) => {
      resolveFirst = resolve;
    });
    const makeConnectorsBody = (fingerprint: string) => ({
      connectors: makeInitialState().connectors.map((c) =>
        c.provider === "slack" ? { ...c, credentialFingerprint: fingerprint } : c,
      ),
      recentEvents: [],
    });

    vi.stubGlobal(
      "fetch",
      vi.fn(async (rawUrl: string | URL | Request, init?: RequestInit) => {
        const url =
          typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
        if (url.endsWith("/api/channels/connectors")) {
          connectorsCall += 1;
          if (connectorsCall === 1) {
            init?.signal?.addEventListener("abort", () => {
              firstAborted = true;
            });
            return firstPromise;
          }
          return jsonResponse(makeConnectorsBody("sha256:fresh-latest"));
        }
        if (url.endsWith("/api/channels/pairings")) {
          return jsonResponse({ pairings: [], pending: [] });
        }
        if (url.endsWith("/api/channels/tickets")) {
          return jsonResponse({ tickets: [] });
        }
        if (url.endsWith("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            mcpConnectors: [],
            oauthConfiguredProviders: [],
          });
        }
        return jsonResponse({}, 404);
      }),
    );

    renderWithClient(<ChannelsPage />, undefined, { withRouter: true });
    fireEvent.click(await screen.findByTestId("channels-advanced-toggle"));
    fireEvent.click(screen.getByTestId("channels-tab-connectors"));
    await waitFor(() => expect(connectorsCall).toBe(1));

    fireEvent.click(screen.getByTestId("connections-refresh-btn"));

    await waitFor(() => {
      expect(firstAborted).toBe(true);
      expect(screen.getByTestId("connector-card-slack").textContent).toContain(
        "sha256:fresh-latest",
      );
    });

    resolveFirst(jsonResponse(makeConnectorsBody("sha256:stale-old")));
    await Promise.resolve();
    await Promise.resolve();

    expect(screen.getByTestId("connector-card-slack").textContent).toContain("sha256:fresh-latest");
    expect(screen.getByTestId("connector-card-slack").textContent).not.toContain(
      "sha256:stale-old",
    );
  });
});
