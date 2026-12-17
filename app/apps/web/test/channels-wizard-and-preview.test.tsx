import type { OutboundSendPreview } from "@codeden/contracts";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApprovalSendPreviewCard } from "@/components/bots/approval-send-preview-card";
import { BotConnectorBindings } from "@/components/channels/bot-connector-bindings";
import type {
  BotChannelBinding,
  ConnectorGateState,
  ExternalConnectorStatus,
} from "@/components/channels/channels-api";
import {
  ConnectWizardModal,
  parseGoogleOAuthCredentialsJson,
} from "@/components/channels/connect-wizard-modal";
import { EmailSocialCards } from "@/components/channels/email-social-cards";
import { renderWithClient } from "./utils";

function makeConnector(overrides: Partial<ExternalConnectorStatus> = {}): ExternalConnectorStatus {
  return {
    id: "slack-primary",
    kind: "slack",
    label: "회사 Slack",
    transportMode: "socket",
    state: "connected",
    hasCredentials: true,
    credentialFingerprint: "sha256:abcd1234",
    accountLabel: "workspace-team",
    scopes: [],
    allowlist: { allowlistedSenders: ["U123"], allowlistedChannels: [], ownerOnlyChat: true },
    boundBotCount: 1,
    lastInboundAt: null,
    lastOutboundAt: null,
    lastError: null,
    updatedAt: "2026-11-26T10:00:00.000Z",
    ...overrides,
  };
}

describe("Channels Wizard, Email/Social Gate, Bindings & Outbound Send Preview", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("walks through 3-step Slack Socket Mode wizard, calls upsert + test, and never leaks secrets in DOM", async () => {
    let capturedUpsertBody: Record<string, unknown> | null = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/connectors") && init?.method === "POST") {
        capturedUpsertBody = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        return new Response(JSON.stringify({ connector: makeConnector() }), {
          status: 201,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url.endsWith("/api/connectors/slack-primary/test") && init?.method === "POST") {
        return new Response(JSON.stringify({ ok: true, accountLabel: "ops-slack" }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    const onClose = vi.fn();
    const onConnected = vi.fn(async () => {});

    renderWithClient(
      <ConnectWizardModal
        open={true}
        initialKind="slack"
        gateBlocked={false}
        onClose={onClose}
        onConnected={onConnected}
      />,
    );

    const appInput = screen.getByTestId("wizard-slack-app-token");
    const botInput = screen.getByTestId("wizard-slack-bot-token");
    fireEvent.change(appInput, { target: { value: "xapp-super-secret-app-888" } });
    fireEvent.change(botInput, { target: { value: "xoxb-super-secret-value-999" } });

    fireEvent.click(screen.getByTestId("wizard-next-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("wizard-confirm-policy-checkbox")).toBeTruthy();
    });

    fireEvent.change(screen.getByTestId("wizard-allowlist-input"), {
      target: { value: "U_OWNER_1" },
    });
    fireEvent.click(screen.getByTestId("wizard-confirm-policy-checkbox"));
    fireEvent.click(screen.getByTestId("wizard-next-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("wizard-save-test-btn")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("wizard-save-test-btn"));
    await waitFor(() => {
      expect(onConnected).toHaveBeenCalledTimes(1);
    });

    expect(capturedUpsertBody).toMatchObject({
      allowlist: {
        allowlistedSenders: ["U_OWNER_1"],
        allowlistedChannels: [],
        ownerOnlyChat: true,
      },
    });
    expect(document.body.textContent).not.toContain("xoxb-super-secret-value-999");
    expect(document.body.textContent).not.toContain("xapp-super-secret-app-888");
  });

  it("drops a pending disconnect on account replacement or loss of access", () => {
    const open = vi.fn();
    const requests = vi
      .spyOn(globalThis, "fetch")
      .mockRejectedValue(new Error("unexpected request"));
    const card = (connector: ExternalConnectorStatus, blocked = false) => (
      <EmailSocialCards
        connectors={[connector]}
        mcpConnectors={[]}
        gate={{
          blocked,
          code: blocked ? "estop_active" : null,
          estop: blocked,
          hostMode: "normal",
        }}
        onOpenWizard={open}
        onReload={vi.fn(async () => {})}
      />
    );
    const first = makeConnector({ id: "mail-first", kind: "gmail" });
    const second = makeConnector({ id: "mail-second", kind: "gmail" });
    const { rerender } = render(card(first));
    const request = () => fireEvent.click(screen.getByTestId("unified-disconnect-btn-gmail"));
    request();
    expect(screen.getByTestId("connector-disconnect-target").textContent).toContain(first.id);
    rerender(card(second));
    expect(screen.queryByTestId("connector-disconnect-confirm")).toBeNull();
    request();
    expect(screen.getByTestId("connector-disconnect-target").textContent).toContain(second.id);
    rerender(card(second, true));
    rerender(card(second));
    expect(screen.queryByTestId("connector-disconnect-confirm")).toBeNull();
    request();
    fireEvent.click(screen.getByTestId("connector-disconnect-manage"));
    expect(open).toHaveBeenCalledWith("gmail");
    expect(requests).not.toHaveBeenCalled();
  });

  it("disables EmailSocialCards write actions when boot-hold or estop gate is active", () => {
    const gate: ConnectorGateState = {
      blocked: true,
      hostMode: "boot-hold",
      estop: true,
      code: "host_boot_hold",
    };

    renderWithClient(
      <EmailSocialCards
        connectors={[
          makeConnector({
            id: "gmail-primary",
            kind: "gmail",
            label: "업무 Gmail",
            transportMode: "oauth_polling",
          }),
        ]}
        mcpConnectors={[]}
        gate={gate}
        onOpenWizard={vi.fn()}
        onReload={vi.fn(async () => {})}
      />,
    );

    expect(screen.getByText(/boot-hold/i)).toBeTruthy();
    const disabledButtons = Array.from(document.querySelectorAll("button")).filter((b) =>
      b.hasAttribute("disabled"),
    );
    expect(disabledButtons.length).toBeGreaterThan(0);
  });

  it("renders OutboundSendPreviewCard target, subject, attachment sha256, and body preview", () => {
    const preview: OutboundSendPreview = {
      connectorId: "gmail-primary",
      kind: "gmail",
      accountLabel: "owner@example.com",
      recipientsOrTarget: ["client@example.com"],
      subject: "분기 보고서 초안",
      bodyPreview: "첨부된 분기 요약 문서를 확인해 주세요.",
      attachmentCount: 1,
      attachmentSha256s: ["a".repeat(64)],
      payloadSha256: "b".repeat(64),
    };

    renderWithClient(<ApprovalSendPreviewCard cardId="appr-1" preview={preview} />);

    expect(screen.getByTestId("send-preview-appr-1")).toBeTruthy();
    expect(screen.getByTestId("send-preview-target-appr-1").textContent).toContain(
      "[Gmail] client@example.com",
    );
    expect(screen.getByTestId("send-preview-subject-appr-1").textContent).toContain(
      "분기 보고서 초안",
    );
    expect(document.body.textContent).toContain("aaaaaaaa");
    expect(document.body.textContent).toContain("첨부된 분기 요약 문서를 확인해 주세요.");
  });

  it("manages per-bot channel bindings cleanly without leaking secrets", async () => {
    let bindings: BotChannelBinding[] = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings") &&
        (!init?.method || init.method === "GET")
      ) {
        return new Response(JSON.stringify({ bindings }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
        init?.method === "PUT"
      ) {
        const parsed = JSON.parse(String(init.body ?? "{}")) as { ownerOnlyChat?: boolean };
        if (parsed.ownerOnlyChat === false) {
          return new Response(
            JSON.stringify({
              error: {
                code: "subscription_owner_only_required",
                message: "Subscription-login bot bot-1 requires ownerOnlyChat=true",
              },
            }),
            { status: 403, headers: { "Content-Type": "application/json" } },
          );
        }
        bindings = [
          {
            botId: "bot-1",
            connectorId: "slack-primary",
            kind: "slack",
            label: "회사 Slack",
            mode: "send_with_approval",
            ownerOnlyChat: true,
            allowlist: { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true },
            createdAt: "2026-11-26T10:00:00.000Z",
            updatedAt: "2026-11-26T10:00:00.000Z",
          },
        ];
        return new Response(JSON.stringify({ binding: bindings[0] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
        init?.method === "DELETE"
      ) {
        bindings = [];
        return new Response(JSON.stringify({ ok: true }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<BotConnectorBindings botId="bot-1" connectors={[makeConnector()]} />);

    const ownerOnlyToggle = screen.getByTestId("binding-owner-only-toggle") as HTMLInputElement;
    expect(ownerOnlyToggle.checked).toBe(true);

    const saveBtn = screen.getByTestId("binding-save-btn");
    fireEvent.click(saveBtn);

    await waitFor(() => {
      const putCall = fetchMock.mock.calls.find(
        ([reqUrl, reqInit]) =>
          String(reqUrl).endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
          reqInit?.method === "PUT",
      );
      expect(putCall).toBeTruthy();
      expect(JSON.parse(String(putCall?.[1]?.body ?? "{}"))).toMatchObject({
        mode: "read_only",
        ownerOnlyChat: true,
      });
    });

    fireEvent.click(ownerOnlyToggle);
    expect(ownerOnlyToggle.checked).toBe(false);
    fireEvent.click(saveBtn);

    await waitFor(() => {
      expect(screen.getByTestId("binding-error-banner").textContent).toContain(
        "구독 로그인을 쓰는 봇은 소유자 전용 대화를 끌 수 없습니다.",
      );
    });
  });

  it("explains the direct API owner-only rejection when saving an open channel binding", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings") &&
        (!init?.method || init.method === "GET")
      ) {
        return new Response(JSON.stringify({ bindings: [] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (
        url.endsWith("/api/connectors/bots/bot-1/bindings/slack-primary") &&
        init?.method === "PUT"
      ) {
        return new Response(
          JSON.stringify({
            error: {
              code: "direct_api_owner_only_chat_required",
              message: "Direct API bots require ownerOnlyChat=true",
            },
          }),
          { status: 403, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<BotConnectorBindings botId="bot-1" connectors={[makeConnector()]} />);

    const ownerOnlyToggle = screen.getByTestId("binding-owner-only-toggle") as HTMLInputElement;
    fireEvent.click(ownerOnlyToggle);
    expect(ownerOnlyToggle.checked).toBe(false);
    fireEvent.click(screen.getByTestId("binding-save-btn"));

    await waitFor(() => {
      const banner = screen.getByTestId("binding-error-banner").textContent ?? "";
      expect(banner).toContain("직접 API를 쓰는 봇은 소유자 전용 대화를 끌 수 없습니다.");
      expect(banner).not.toContain("direct_api_owner_only_chat_required");
    });
  });

  it("parses Google credentials.json and supports 1-click preconfigured Gmail OAuth with auto-open browser", async () => {
    expect(
      parseGoogleOAuthCredentialsJson(
        JSON.stringify({ installed: { client_id: "cid-inst", client_secret: "sec-inst" } }),
      ),
    ).toEqual({ clientId: "cid-inst", clientSecret: "sec-inst" });
    expect(
      parseGoogleOAuthCredentialsJson(JSON.stringify({ web: { client_id: "cid-web" } })),
    ).toEqual({ clientId: "cid-web" });
    expect(() => parseGoogleOAuthCredentialsJson("bad-json")).toThrow();

    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    let capturedBody: Record<string, unknown> | null = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/connectors/gmail-primary/oauth/start") && init?.method === "POST") {
        capturedBody = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        return new Response(
          JSON.stringify({
            state: "st-1click-0001",
            authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth?state=st-1click-0001",
            redirectUri: "http://127.0.0.1:43210/oauth/callback",
            expiresAt: "2026-11-27T12:00:00.000Z",
            mode: "loopback",
            scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
          }),
          { status: 201, headers: { "Content-Type": "application/json" } },
        );
      }
      if (url.endsWith("/api/connectors")) {
        return new Response(
          JSON.stringify({
            connectors: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            mcpConnectors: [],
            oauthConfiguredProviders: ["gmail"],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <ConnectWizardModal
        open={true}
        initialKind="gmail"
        gateBlocked={false}
        oauthConfiguredProviders={["gmail"]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
    );

    expect(screen.queryByTestId("wizard-advanced-panel")).toBeNull();
    expect(document.body.textContent).not.toContain("taint=1");
    expect(document.body.textContent).not.toContain("CodeDen");

    const connectBtn = screen.getByTestId("wizard-oauth-connect-btn");
    expect(connectBtn.textContent).toContain("Google로 연결");
    fireEvent.click(connectBtn);

    await waitFor(() => {
      expect(screen.getByTestId("wizard-oauth-pending-banner")).toBeTruthy();
    });
    expect(capturedBody).toMatchObject({ kind: "gmail", mode: "loopback" });
    expect(capturedBody).not.toHaveProperty("clientId");
    expect(openSpy).toHaveBeenCalledWith(
      "https://accounts.google.com/o/oauth2/v2/auth?state=st-1click-0001",
      "_blank",
      "noopener,noreferrer",
    );
  });

  it("imports credentials.json in self-hosted Gmail OAuth flow without exposing secret in DOM", async () => {
    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    let capturedBody: Record<string, unknown> | null = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      if (url.endsWith("/api/connectors/gmail-primary/oauth/start") && init?.method === "POST") {
        capturedBody = JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>;
        return new Response(
          JSON.stringify({
            state: "st-selfhost-0002",
            authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth?state=st-selfhost-0002",
            redirectUri: "http://127.0.0.1:43211/oauth/callback",
            expiresAt: "2026-11-27T12:00:00.000Z",
            mode: "loopback",
            scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
          }),
          { status: 201, headers: { "Content-Type": "application/json" } },
        );
      }
      if (url.endsWith("/api/connectors")) {
        return new Response(
          JSON.stringify({
            connectors: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
            mcpConnectors: [],
            oauthConfiguredProviders: [],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response("Not Found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(
      <ConnectWizardModal
        open={true}
        initialKind="gmail"
        gateBlocked={false}
        oauthConfiguredProviders={[]}
        onClose={vi.fn()}
        onConnected={vi.fn(async () => {})}
      />,
    );

    const fileInput = screen.getByTestId("wizard-credentials-file-input") as HTMLInputElement;
    const jsonFile = new File(
      [
        JSON.stringify({
          installed: {
            client_id: "selfhost-cid-1234.apps.googleusercontent.com",
            client_secret: "GOCSPX-never-leak-me",
          },
        }),
      ],
      "credentials.json",
      { type: "application/json" },
    );
    fireEvent.change(fileInput, { target: { files: [jsonFile] } });

    await waitFor(() => {
      expect(screen.getByTestId("wizard-credentials-loaded-badge")).toBeTruthy();
    });
    expect(document.body.textContent).not.toContain("GOCSPX-never-leak-me");

    fireEvent.click(screen.getByTestId("wizard-oauth-connect-btn"));
    await waitFor(() => {
      expect(capturedBody).toMatchObject({
        kind: "gmail",
        clientId: "selfhost-cid-1234.apps.googleusercontent.com",
        clientSecret: "GOCSPX-never-leak-me",
        mode: "loopback",
      });
    });
    expect(openSpy).toHaveBeenCalledTimes(1);
  });
});
